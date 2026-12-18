use crate::app::diagnostics::{synthetic_demo_telemetry, PerfMonitor, SelfTestState};
use crate::app::state::{NotchApp, SharedState};
use crate::config::{
    is_desktop_shortcut_present, is_fullscreen_active, is_startup_enabled,
    is_windows_animation_enabled, AppConfig,
};
use crate::icons::IconLoader;
use crate::monitor::{enumerate_monitors, resolve_monitor, DisplayChangeWatcher};
use crate::physics::{docked_slot_rect, GooeyBlob, Spring, Spring2D};
use crate::platform::{get_cursor_logical, is_left_mouse_down};
use crate::telemetry::{current_thread_cpu_us, TelemetryService};
use crate::ui::metrics::{compute_sample_mask, pill_readout_key};
use crate::ui::{request_single_repaint, ChartCache, PillGalleyCache};
use crate::window::{collapsed_size, compact_dock_window_rect};
use eframe::egui::{self, Pos2, Vec2};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};

impl Drop for NotchApp {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.stop = true;
            cvar.notify_all();
        }
        if self.debug_anim && !self.debug_log_lines.is_empty() {
            let log_path = std::env::temp_dir().join("notchelemetry_debug_anim.log");
            let _ = std::fs::write(&log_path, self.debug_log_lines.join("\n"));
        }
        self.perf.flush_to_disk();
    }
}

impl NotchApp {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        ctx: egui::Context,
        cfg: AppConfig,
        debug_anim: bool,
        perf_enabled: bool,
        gl_info: &str,
        perf_scenario: Option<String>,
        demo_fixed: bool,
        capture_scenario: Option<String>,
    ) -> Self {
        let monitors = enumerate_monitors();
        let init_mon = resolve_monitor(&monitors, cfg.monitor_id.as_deref()).clone();
        #[cfg(target_os = "linux")]
        let init_ppp = init_mon.scale.max(1.0);
        #[cfg(not(target_os = "linux"))]
        let init_ppp = 1.0;
        let work = init_mon.work_rect_for_ppp(init_ppp);
        let col_sz = collapsed_size(cfg.dock_edge, &cfg.pill_metrics, false);
        let init_win = compact_dock_window_rect(work, cfg.dock_edge, cfg.dock_ratio, col_sz, 0.0);
        let init_slot = docked_slot_rect(work, cfg.dock_edge, cfg.dock_ratio, col_sz);
        let init_screen_hit = init_slot.expand(6.0);

        let watcher_cpu_us = Arc::new(AtomicU64::new(0));
        let anim_active = Arc::new(AtomicBool::new(false));
        let shared = Arc::new((
            Mutex::new(SharedState {
                work_rect: work,
                hit_rect: init_screen_hit,
                is_open: false,
                pinned: false,
                in_settings: false,
                dragging: false,
                dismiss_requested: false,
                want_passthrough: false,
                needs_passthrough_watch: false,
                stop: false,
                last_pill_key: 0,
                perf_mode: perf_enabled,
                pill_metrics: cfg.pill_metrics,
                auto_hide_fullscreen: cfg.auto_hide_fullscreen,
                fullscreen_active: false,
            }),
            Condvar::new(),
        ));

        let wake_ctx = ctx.clone();
        let telem_shared = shared.clone();
        let initial_mask = compute_sample_mask(false, &cfg.pill_metrics);
        let telemetry = TelemetryService::spawn(initial_mask, move |snap| {
            let mut should_wake = true;
            if let Ok(mut st) = telem_shared.0.lock() {
                // Lightweight 1 Hz fullscreen check (~2us) on the existing telemetry thread
                if st.auto_hide_fullscreen && !st.dragging && !st.in_settings {
                    let fs = is_fullscreen_active();
                    if fs != st.fullscreen_active {
                        st.fullscreen_active = fs;
                        st.last_pill_key = pill_readout_key(snap, &st.pill_metrics);
                        drop(st);
                        request_single_repaint(&wake_ctx);
                        return;
                    }
                }
                if st.is_open || st.dragging {
                    should_wake = true;
                } else if st.fullscreen_active {
                    should_wake = st.perf_mode;
                } else {
                    // When collapsed, wake UI ONLY if an enabled pill metric actually changed
                    // (or in --perf mode once per second so the perf logger ticks cleanly).
                    let new_key = pill_readout_key(snap, &st.pill_metrics);
                    if new_key != st.last_pill_key {
                        st.last_pill_key = new_key;
                        should_wake = true;
                    } else {
                        should_wake = st.perf_mode;
                    }
                }
            }
            if should_wake {
                request_single_repaint(&wake_ctx);
            }
        });
        let initial_state = if demo_fixed {
            synthetic_demo_telemetry()
        } else {
            telemetry.snapshot()
        };
        let cached_telem_version = telemetry.version.load(Ordering::Relaxed);
        if let Ok(mut st) = shared.0.lock() {
            st.last_pill_key = pill_readout_key(&initial_state.latest, &cfg.pill_metrics);
        }

        let dw_ctx = ctx.clone();
        let display_watcher = DisplayChangeWatcher::spawn(move || {
            request_single_repaint(&dw_ctx);
        });

        let icon_ctx = ctx.clone();
        let icon_loader = IconLoader::spawn(move || {
            icon_ctx.request_repaint();
        });

        spawn_input_watcher(
            ctx,
            watcher_cpu_us.clone(),
            anim_active.clone(),
            shared.clone(),
        );

        let now = Instant::now();
        let selftest_on = std::env::var_os("NOTCH_ANIM_SELFTEST").is_some();
        let win_anim_enabled = is_windows_animation_enabled();
        let prev_dock_before_drag = (cfg.dock_edge, cfg.dock_ratio);

        Self {
            telemetry,
            cached_telemetry: initial_state,
            cached_telem_version,
            icon_loader,
            icon_cache: HashMap::new(),
            cfg,
            pos_spring: Spring2D::with_ratio(init_slot.center(), 260.0, 0.56),
            w_spring: Spring::with_ratio(col_sz.x, 300.0, 0.52),
            h_spring: Spring::with_ratio(col_sz.y, 225.0, 0.54),
            r_spring: Spring::with_ratio(16.0, 240.0, 0.56),
            open_spring: Spring::with_ratio(0.0, 240.0, 0.68),
            scale_spring: Spring2D::with_ratio(Pos2::new(1.0, 1.0), 420.0, 0.52),
            hover_lean: Spring2D::with_ratio(Pos2::ZERO, 180.0, 0.72),
            blob: GooeyBlob::new(),
            ripples: Vec::new(),
            target_open: false,
            pinned_open: false,
            show_settings: false,
            dialog_open: false,
            quit_after_close: false,
            dragging_free: false,
            drag_grab_offset: Vec2::ZERO,
            drag_pending_after_collapse: false,
            landing_pending: false,
            press_down_on_blob: false,
            was_hovered: false,
            active_snap: None,
            prev_dock_before_drag,
            prev_monitor_before_drag: init_mon.id.clone(),
            prev_snapped_center: false,
            drag_guide_alpha: 0.0,
            drag_ghost_rect: None,
            cursor_outside_work: None,
            last_drag_readout: String::new(),
            last_pill_click: None,
            monitors,
            active_monitor_id: init_mon.id,
            last_ppp: init_ppp,
            display_watcher,
            hidden_for_fullscreen: false,
            fullscreen_override: false,
            last_work_rect: work,
            last_work_check: now - Duration::from_secs(5),
            win_rect: init_win,
            pending_win_rect: None,
            resize_clear_stage: 0,
            compact_shrink_at: None,
            passthrough_applied: false,
            #[cfg(target_os = "linux")]
            x11_window_id: None,
            #[cfg(target_os = "linux")]
            x11_overlay_synced: false,
            pill_cache: PillGalleyCache::default(),
            chart_cache: ChartCache::default(),
            start_instant: now,
            last_frame: now,
            was_animating: false,
            win_anim_enabled,
            startup_enabled: is_startup_enabled(),
            desktop_icon_enabled: is_desktop_shortcut_present(),
            watcher_cpu_us,
            anim_active,
            shared,
            debug_anim,
            close_session_start: None,
            close_update_counter: 0,
            debug_log_lines: Vec::new(),
            selftest: if selftest_on {
                Some(SelfTestState {
                    phase: 0,
                    phase_start: now,
                })
            } else {
                None
            },
            perf: PerfMonitor::new(perf_enabled, gl_info, perf_scenario),
            demo_fixed,
            capture_scenario,
            capture_phase: 0,
            capture_start: now,
            capture_rect_written: false,
        }
    }
}

/// Dedicated Condvar-blocking watcher + 60Hz unfocused animation pump:
/// Completely blocks on Condvar (0% CPU, 0 polling) whenever collapsed & settled!
fn spawn_input_watcher(
    ctx: egui::Context,
    wcpu_ref: Arc<AtomicU64>,
    anim_flag: Arc<AtomicBool>,
    shared_ref: Arc<(Mutex<SharedState>, Condvar)>,
) {
    std::thread::spawn(move || {
        let (lock, cvar) = &*shared_ref;
        let mut prev_lbtn = false;
        let mut guard = lock.lock().unwrap();
        while !guard.stop {
            let is_anim = anim_flag.load(Ordering::Relaxed);
            let need_watch =
                is_anim || guard.is_open || guard.dragging || guard.needs_passthrough_watch;
            if !need_watch {
                prev_lbtn = false;
                wcpu_ref.store(current_thread_cpu_us(), Ordering::Relaxed);
                guard = cvar.wait(guard).unwrap();
                continue;
            }

            let st = *guard;
            drop(guard);

            let ppp = ctx.pixels_per_point().max(1.0);
            let cur = if st.needs_passthrough_watch
                || (st.is_open && !st.pinned && !st.dragging && !st.in_settings)
            {
                get_cursor_logical(ppp)
            } else {
                None
            };

            let mut need_wake = is_anim && !st.dragging;
            let next_passthrough = if st.needs_passthrough_watch {
                if st.dragging || st.in_settings {
                    false
                } else if let Some(c) = cur {
                    !st.hit_rect.contains(c)
                } else {
                    !st.is_open
                }
            } else {
                false
            };

            let mut dismiss = false;
            if st.is_open && !st.pinned && !st.dragging && !st.in_settings {
                let lbtn = is_left_mouse_down();
                if lbtn && !prev_lbtn {
                    if let Some(c) = cur {
                        if !st.hit_rect.contains(c) {
                            dismiss = true;
                            need_wake = true;
                        }
                    }
                }
                prev_lbtn = lbtn;
            } else {
                prev_lbtn = false;
            }

            guard = lock.lock().unwrap();
            if next_passthrough != guard.want_passthrough {
                guard.want_passthrough = next_passthrough;
                need_wake = true;
            }
            if dismiss {
                guard.dismiss_requested = true;
            }
            if guard.stop {
                break;
            }

            if need_wake {
                ctx.request_repaint();
            }

            wcpu_ref.store(current_thread_cpu_us(), Ordering::Relaxed);

            // Cap animation pump at 60Hz (16ms), full-screen drag at ~33Hz (30ms -> <5% CPU),
            // and outside-click/passthrough poll at 60ms max
            let sleep_ms = if st.dragging {
                30
            } else if is_anim {
                16
            } else {
                60
            };
            let (next_g, _) = cvar
                .wait_timeout(guard, Duration::from_millis(sleep_ms))
                .unwrap();
            guard = next_g;
        }
    });
}
