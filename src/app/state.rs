use crate::app::diagnostics::{PerfMonitor, SelfTestState};
use crate::config::{AppConfig, DockEdge, PillMetrics, ThemeMode};
use crate::icons::IconLoader;
use crate::monitor::{resolve_monitor, DisplayChangeWatcher, MonitorInfo};
use crate::physics::{GooeyBlob, MagneticSnap, Ripple, Spring, Spring2D};
use crate::telemetry::{TelemetryService, TelemetryState};
use crate::ui::{CachedIcon, ChartCache, PillGalleyCache};
use crate::window::{collapsed_size, compute_expanded_height, EXPANDED_W};
use eframe::egui::{self, ColorImage, Pos2, Rect, TextureOptions, Vec2};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Arc, Condvar, Mutex,
};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub(super) struct SharedState {
    pub(super) work_rect: Rect,
    pub(super) hit_rect: Rect,
    pub(super) is_open: bool,
    pub(super) pinned: bool,
    pub(super) in_settings: bool,
    pub(super) dragging: bool,
    pub(super) dismiss_requested: bool,
    pub(super) want_passthrough: bool,
    pub(super) needs_passthrough_watch: bool,
    pub(super) stop: bool,
    pub(super) last_pill_key: u64,
    pub(super) perf_mode: bool,
    pub(super) pill_metrics: PillMetrics,
    pub(super) auto_hide_fullscreen: bool,
    pub(super) fullscreen_active: bool,
}

pub(super) trait SpringTargetPos {
    fn target_pos(&self, y: &Spring) -> Pos2;
}

impl SpringTargetPos for Spring {
    fn target_pos(&self, y: &Spring) -> Pos2 {
        Pos2::new(self.target, y.target)
    }
}

pub(crate) struct NotchApp {
    pub(super) telemetry: TelemetryService,
    pub(super) cached_telemetry: TelemetryState,
    pub(super) cached_telem_version: u64,
    pub(super) icon_loader: IconLoader,
    pub(super) icon_cache: HashMap<String, CachedIcon>,
    pub(super) cfg: AppConfig,

    // Spring physics core (all state transitions change TARGETS only)
    pub(super) pos_spring: Spring2D,
    pub(super) w_spring: Spring,
    pub(super) h_spring: Spring,
    pub(super) r_spring: Spring,
    pub(super) open_spring: Spring,
    pub(super) scale_spring: Spring2D,
    pub(super) hover_lean: Spring2D,
    pub(super) blob: GooeyBlob,
    pub(super) ripples: Vec<Ripple>,

    // Interaction & state machine
    pub(super) target_open: bool,
    pub(super) pinned_open: bool,
    pub(super) show_settings: bool,
    pub(super) dialog_open: bool,
    pub(super) quit_after_close: bool,
    pub(super) dragging_free: bool,
    pub(super) drag_grab_offset: Vec2,
    pub(super) drag_pending_after_collapse: bool,
    pub(super) landing_pending: bool,
    pub(super) press_down_on_blob: bool,
    pub(super) was_hovered: bool,
    pub(super) active_snap: Option<MagneticSnap>,
    pub(super) prev_dock_before_drag: (DockEdge, f32),
    pub(super) prev_monitor_before_drag: String,
    pub(super) prev_snapped_center: bool,
    pub(super) drag_guide_alpha: f32,
    pub(super) drag_ghost_rect: Option<Rect>,
    pub(super) cursor_outside_work: Option<Pos2>,
    pub(super) last_drag_readout: String,
    pub(super) last_pill_click: Option<Instant>,
    pub(super) monitors: Vec<MonitorInfo>,
    pub(super) active_monitor_id: String,
    pub(super) last_ppp: f32,
    pub(super) display_watcher: DisplayChangeWatcher,
    pub(super) hidden_for_fullscreen: bool,
    pub(super) fullscreen_override: bool,
    pub(super) last_work_rect: Rect,
    pub(super) last_work_check: Instant,
    pub(super) win_rect: Rect,
    pub(super) pending_win_rect: Option<Rect>,
    /// 0 = normal, 1 = swap a transparent (alpha=0) frame at the old size before resizing,
    /// 2 = apply the queued resize on the now-transparent HWND (so DWM stretches only alpha=0).
    pub(super) resize_clear_stage: u8,
    pub(super) compact_shrink_at: Option<Instant>,
    pub(super) passthrough_applied: bool,
    #[cfg(target_os = "linux")]
    pub(super) x11_window_id: Option<u32>,
    #[cfg(target_os = "linux")]
    pub(super) x11_overlay_synced: bool,
    pub(super) pill_cache: PillGalleyCache,
    pub(super) chart_cache: ChartCache,

    // Timing & Windows Reduce Motion preference (used solely to shorten/skip open/close & drag animations)
    pub(super) start_instant: Instant,
    pub(super) last_frame: Instant,
    pub(super) was_animating: bool,
    pub(super) win_anim_enabled: bool,

    // OS toggles & background threads
    pub(super) startup_enabled: bool,
    pub(super) desktop_icon_enabled: bool,
    pub(super) watcher_cpu_us: Arc<AtomicU64>,
    pub(super) anim_active: Arc<AtomicBool>,
    pub(super) shared: Arc<(Mutex<SharedState>, Condvar)>,

    // Diagnostics (--debug-anim / --perf / self-test / --demo-fixed / --capture-scenario)
    pub(super) debug_anim: bool,
    pub(super) close_session_start: Option<Instant>,
    pub(super) close_update_counter: usize,
    pub(super) debug_log_lines: Vec<String>,
    pub(super) selftest: Option<SelfTestState>,
    pub(super) perf: PerfMonitor,
    pub(super) demo_fixed: bool,
    pub(super) capture_scenario: Option<String>,
    pub(super) capture_phase: u8,
    pub(super) capture_start: Instant,
    pub(super) capture_rect_written: bool,
}

impl NotchApp {
    pub(super) fn wake_watcher(&self) {
        self.shared.1.notify_one();
    }

    pub(super) fn current_collapsed_size(&self, edge: DockEdge) -> Vec2 {
        collapsed_size(
            edge,
            &self.cfg.pill_metrics,
            self.cached_telemetry.latest.battery.is_some(),
        )
    }

    pub(super) fn active_monitor(&self) -> &MonitorInfo {
        resolve_monitor(&self.monitors, Some(&self.active_monitor_id))
    }

    pub(super) fn current_expanded_size(&self) -> Vec2 {
        let s = &self.cached_telemetry.latest;
        let has_bat = s.battery.is_some();
        let has_gpu =
            s.gpu_percent.is_some() || s.gpu_vram_used_mb.is_some() || s.gpu_temp_c.is_some();
        let mut h = compute_expanded_height(
            self.show_settings,
            self.cfg.theme_mode == ThemeMode::Custom,
            has_gpu,
            has_bat,
            self.cfg.shortcuts.len(),
        );
        if self.show_settings {
            let max_h = (self.last_work_rect.height() - 16.0).max(360.0);
            h = h.min(max_h);
        }
        Vec2::new(EXPANDED_W, h)
    }

    pub(super) fn poll_loaded_icons(&mut self, ctx: &egui::Context) {
        for (path, maybe_icon) in self.icon_loader.poll() {
            if let Some(img) = maybe_icon {
                let color_image = ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.rgba,
                );
                let handle = ctx.load_texture(
                    format!("ql_icon_{}", path),
                    color_image,
                    TextureOptions::LINEAR,
                );
                self.icon_cache.insert(path, CachedIcon::Loaded(handle));
            } else {
                self.icon_cache.insert(path, CachedIcon::Failed);
            }
        }
    }

    pub(super) fn all_springs_settled(&self) -> bool {
        self.pos_spring.is_settled()
            && self.w_spring.is_settled()
            && self.h_spring.is_settled()
            && self.r_spring.is_settled()
            && self.open_spring.is_settled()
            && self.scale_spring.is_settled()
            && self.hover_lean.is_settled()
            && self.blob.is_settled()
            && self.ripples.is_empty()
    }

    pub(super) fn settle_all_if_close(&mut self) -> bool {
        let s1 = self.pos_spring.settle_if_close();
        let s2 = self.w_spring.settle_if_close();
        let s3 = self.h_spring.settle_if_close();
        let s4 = self.r_spring.settle_if_close();
        let s5 = self.open_spring.settle_if_close();
        let s6 = self.scale_spring.settle_if_close();
        let s7 = self.hover_lean.settle_if_close();
        let s8 = self.blob.settle_if_close();
        s1 && s2 && s3 && s4 && s5 && s6 && s7 && s8 && self.ripples.is_empty()
    }
}
