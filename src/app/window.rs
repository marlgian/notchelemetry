use crate::app::state::NotchApp;
use crate::config::{save_config, DockEdge};
use crate::monitor::{enumerate_monitors, primary_monitor, resolve_monitor};
use crate::physics::docked_slot_rect;
use crate::ui::metrics::compute_sample_mask;
use crate::ui::request_single_repaint;
use crate::window::compact_dock_window_rect;
use eframe::egui::{self, Rect, Vec2, ViewportCommand};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

impl NotchApp {
    pub(super) fn move_to_monitor(
        &mut self,
        ctx: &egui::Context,
        mon_id: String,
        is_primary: bool,
    ) {
        self.monitors = enumerate_monitors();
        let target_mon = resolve_monitor(&self.monitors, Some(&mon_id)).clone();
        let ppp = ctx.pixels_per_point().max(1.0);
        let work = target_mon.work_rect_for_ppp(ppp);
        self.active_monitor_id = target_mon.id.clone();
        self.cfg.monitor_id = if is_primary || target_mon.is_primary {
            None
        } else {
            Some(target_mon.id)
        };
        self.last_work_rect = work;
        save_config(&self.cfg);

        let sz = if self.target_open {
            self.current_expanded_size()
        } else {
            self.current_collapsed_size(self.cfg.dock_edge)
        };
        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz);
        let margin = if self.target_open { 44.0 } else { 0.0 };
        let need_win =
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz, margin);
        self.apply_window_rect(ctx, need_win);
        self.pos_spring.snap_to(slot.center());
        self.w_spring.snap_to(sz.x);
        self.h_spring.snap_to(sz.y);
        self.compact_shrink_at = None;
        ctx.request_repaint();
    }

    pub(super) fn reset_position_to_top_center(&mut self, ctx: &egui::Context, _work: Rect) {
        self.monitors = enumerate_monitors();
        let primary = primary_monitor(&self.monitors).clone();
        let ppp = ctx.pixels_per_point().max(1.0);
        let work = primary.work_rect_for_ppp(ppp);
        let changing_monitor = self.active_monitor_id != primary.id;

        self.dragging_free = false;
        self.drag_pending_after_collapse = false;
        self.active_snap = None;
        self.cursor_outside_work = None;
        self.active_monitor_id = primary.id;
        self.cfg.monitor_id = None;
        self.cfg.dock_edge = DockEdge::Top;
        self.cfg.dock_ratio = 0.5;
        self.last_work_rect = work;
        save_config(&self.cfg);

        if self.target_open {
            let exp_sz = self.current_expanded_size();
            let slot = docked_slot_rect(work, DockEdge::Top, 0.5, exp_sz);
            let need_win = compact_dock_window_rect(work, DockEdge::Top, 0.5, exp_sz, 44.0);
            self.apply_window_rect(ctx, need_win);
            if changing_monitor {
                self.pos_spring.snap_to(slot.center());
            } else {
                self.pos_spring.set_params_ratio(220.0, 0.56);
                self.pos_spring.set_target(slot.center());
            }
            self.w_spring.target = exp_sz.x;
            self.h_spring.target = exp_sz.y;
        } else {
            let col_sz = self.current_collapsed_size(DockEdge::Top);
            let slot = docked_slot_rect(work, DockEdge::Top, 0.5, col_sz);
            if changing_monitor {
                let need_win = compact_dock_window_rect(work, DockEdge::Top, 0.5, col_sz, 0.0);
                self.apply_window_rect(ctx, need_win);
                self.pos_spring.snap_to(slot.center());
                self.w_spring.snap_to(col_sz.x);
                self.h_spring.snap_to(col_sz.y);
            } else {
                // Expand to full work area for smooth glide across screen to Top-center!
                self.apply_window_rect(ctx, work);
                self.pos_spring.set_params_ratio(220.0, 0.54);
                self.w_spring.set_params_ratio(260.0, 0.56);
                self.h_spring.set_params_ratio(260.0, 0.56);
                self.pos_spring.set_target(slot.center());
                self.w_spring.target = col_sz.x;
                self.h_spring.target = col_sz.y;
                self.landing_pending = true;
            }
            self.r_spring.target = 16.0;
            self.compact_shrink_at = None;
        }
        if self.cfg.physics_enabled {
            self.blob.poke_dir(Vec2::new(0.0, 1.0), 110.0);
        }
        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    pub(super) fn apply_window_rect(&mut self, ctx: &egui::Context, target: Rect) {
        let effective_cur = self.pending_win_rect.unwrap_or(self.win_rect);
        let pos_changed = (effective_cur.left() - target.left()).abs() > 0.5
            || (effective_cur.top() - target.top()).abs() > 0.5;
        let size_changed = (effective_cur.width() - target.width()).abs() > 0.5
            || (effective_cur.height() - target.height()).abs() > 0.5;
        if !pos_changed && !size_changed {
            return;
        }
        // When transitioning to/from the full-screen drag overlay (or changing monitors/sizes
        // dramatically), defer the OS resize by 1 frame so we first swap a 100% transparent
        // (alpha = 0) framebuffer. Windows DWM then stretches only invisible pixels instead of
        // the stale compact pill for 1 frame!
        let large_transition = (target.width() - self.win_rect.width()).abs() > 160.0
            || (target.height() - self.win_rect.height()).abs() > 160.0;
        let is_fullscreen_resize = (target.width() > 600.0 || self.win_rect.width() > 600.0)
            && large_transition
            && self.start_instant.elapsed() > Duration::from_millis(150);
        if is_fullscreen_resize {
            self.pending_win_rect = Some(target);
            if self.resize_clear_stage == 0 {
                self.resize_clear_stage = 1;
            }
            ctx.request_repaint();
            return;
        }
        self.pending_win_rect = None;
        self.resize_clear_stage = 0;
        self.commit_window_rect_now(ctx, target);
    }

    pub(super) fn commit_window_rect_now(&mut self, ctx: &egui::Context, target: Rect) {
        let pos_changed = (self.win_rect.left() - target.left()).abs() > 0.5
            || (self.win_rect.top() - target.top()).abs() > 0.5;
        let size_changed = (self.win_rect.width() - target.width()).abs() > 0.5
            || (self.win_rect.height() - target.height()).abs() > 0.5;
        if pos_changed {
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target.min));
        }
        if size_changed {
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(target.size()));
        }
        if pos_changed || size_changed {
            self.win_rect = target;
        }
    }

    /// Synchronize OS window size cleanly:
    /// - Full primary work area while free-dragging, landing glide, or guide fade-out (unclipped drag + guides!)
    /// - Compact expanded bounds while open/animating (zero resize during close!)
    /// - Exact pill bounds while resting collapsed (0 margin when IdleMotion::Off -> Condvar-sleeping watcher!)
    pub(super) fn sync_overlay_window(
        &mut self,
        ctx: &egui::Context,
        ppp: f32,
        now: Instant,
    ) -> Rect {
        let display_changed = self.display_watcher.take_changed();
        let ppp_changed = (ppp - self.last_ppp).abs() > 0.01;
        // DisplayChangeWatcher handles WM_DISPLAYCHANGE / SPI_SETWORKAREA immediately;
        // keep only a low-frequency 30s fallback poll to avoid unnecessary monitor enumeration.
        let periodic = now.duration_since(self.last_work_check) >= Duration::from_secs(30);

        if display_changed || ppp_changed || periodic {
            self.last_work_check = now;
            self.last_ppp = ppp;
            self.monitors = enumerate_monitors();
            if !self.dragging_free {
                let desired_id = self.cfg.monitor_id.as_deref();
                let resolved = resolve_monitor(&self.monitors, desired_id);
                if resolved.id != self.active_monitor_id {
                    self.active_monitor_id = resolved.id.clone();
                }
            }
        }

        let work = self.active_monitor().work_rect_for_ppp(ppp);
        let work_changed = (self.last_work_rect.left() - work.left()).abs() > 1.0
            || (self.last_work_rect.top() - work.top()).abs() > 1.0
            || (self.last_work_rect.width() - work.width()).abs() > 1.0
            || (self.last_work_rect.height() - work.height()).abs() > 1.0;

        if work_changed || ppp_changed || display_changed {
            self.last_work_rect = work;
            if !self.dragging_free {
                let sz = if self.target_open {
                    self.current_expanded_size()
                } else {
                    self.current_collapsed_size(self.cfg.dock_edge)
                };
                let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz);
                if ppp_changed
                    || display_changed
                    || self.start_instant.elapsed() < Duration::from_millis(250)
                {
                    self.pos_spring.snap_to(slot.center());
                } else {
                    self.pos_spring.set_target(slot.center());
                }
            }
        }

        if self.hidden_for_fullscreen {
            return work;
        }

        let desired_win = if self.dragging_free
            || self.landing_pending
            || self.drag_guide_alpha > 0.005
        {
            work
        } else if self.target_open {
            let exp_sz = self.current_expanded_size();
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz, 44.0)
        } else if self.all_springs_settled() {
            let shrink_ready = self.compact_shrink_at.map(|t| now >= t).unwrap_or(true);
            if shrink_ready {
                self.compact_shrink_at = None;
                let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
                compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz, 0.0)
            } else {
                self.win_rect
            }
        } else {
            self.win_rect
        };

        self.apply_window_rect(ctx, desired_win);
        work
    }

    /// Processes tray icon events and fullscreen auto-hide transitions.
    /// Returns `Some(work)` to continue the frame, or `None` if quit was requested.
    pub(super) fn handle_tray_and_fullscreen(
        &mut self,
        ctx: &egui::Context,
        mut work: Rect,
        ppp: f32,
        now: Instant,
        fullscreen_active: bool,
    ) -> Option<Rect> {
        // Handle system tray icon actions (left-click = open/show even in fullscreen, right-click Quit)
        if self.display_watcher.take_tray_quit() {
            self.display_watcher.set_tray_visible(false);
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return None;
        }
        let tray_open = self.display_watcher.take_tray_open();
        if tray_open {
            if self.hidden_for_fullscreen {
                self.fullscreen_override = true;
                self.hidden_for_fullscreen = false;
                self.display_watcher.set_tray_visible(false);
                self.perf.vp_cmds += 1;
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                #[cfg(target_os = "linux")]
                if let Some(win_id) = self.x11_window_id {
                    let _ = crate::platform::configure_x11_overlay_window(win_id);
                }
                work = self.sync_overlay_window(ctx, ppp, now);
                self.telemetry
                    .set_sample_mask(compute_sample_mask(true, &self.cfg.pill_metrics));
                self.request_open(ctx, work);
            } else if self.target_open {
                self.request_close(ctx, work, "tray_click");
            } else {
                self.request_open(ctx, work);
            }
        }

        if !fullscreen_active {
            self.fullscreen_override = false;
        }

        let want_hidden = self.cfg.auto_hide_fullscreen
            && fullscreen_active
            && !self.fullscreen_override
            && !self.dragging_free
            && !self.show_settings
            && !self.dialog_open
            && self.capture_scenario.is_none();
        if want_hidden != self.hidden_for_fullscreen {
            self.hidden_for_fullscreen = want_hidden;
            if want_hidden {
                if self.target_open {
                    self.target_open = false;
                    self.pinned_open = false;
                    let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
                    let slot =
                        docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);
                    self.w_spring.snap_to(col_sz.x);
                    self.h_spring.snap_to(col_sz.y);
                    self.pos_spring.snap_to(slot.center());
                    self.open_spring.snap_to(0.0);
                    self.r_spring.snap_to(16.0);
                    let need_win = compact_dock_window_rect(
                        work,
                        self.cfg.dock_edge,
                        self.cfg.dock_ratio,
                        col_sz,
                        0.0,
                    );
                    self.commit_window_rect_now(ctx, need_win);
                }
                self.anim_active.store(false, Ordering::Relaxed);
                self.telemetry.set_sample_mask(0);
                // Show system tray icon while hidden so user can tap it to open even during fullscreen.
                // Keep ROOT Visible(true) with alpha=0 + MousePassthrough(true) instead of Visible(false),
                // because Windows stops dispatching WM_PAINT/RedrawRequested to hidden HWNDs (which
                // previously left NOTCHelemetry stuck invisible after exiting a fullscreen game!).
                self.display_watcher.set_tray_visible(true);
            } else {
                self.display_watcher.set_tray_visible(false);
                self.perf.vp_cmds += 1;
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                #[cfg(target_os = "linux")]
                if let Some(win_id) = self.x11_window_id {
                    let _ = crate::platform::configure_x11_overlay_window(win_id);
                }
                work = self.sync_overlay_window(ctx, ppp, now);
                self.telemetry.set_sample_mask(compute_sample_mask(
                    self.target_open,
                    &self.cfg.pill_metrics,
                ));
                request_single_repaint(ctx);
            }
        }
        Some(work)
    }

    pub(super) fn sync_target_sizes(&mut self, ctx: &egui::Context, work: Rect) {
        // Keep target size synchronized if Settings / Custom / GPU / Battery / QL / Pill metrics change
        if self.target_open && !self.dragging_free {
            let exp_sz = self.current_expanded_size();
            let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz);
            if (self.h_spring.target - exp_sz.y).abs() > 0.5
                || (self.w_spring.target - exp_sz.x).abs() > 0.5
            {
                self.w_spring.target = exp_sz.x;
                self.h_spring.target = exp_sz.y;
                self.pos_spring.set_target(slot.center());
            }
        } else if !self.target_open && !self.dragging_free && !self.landing_pending {
            let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
            let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);
            if (self.h_spring.target - col_sz.y).abs() > 0.5
                || (self.w_spring.target - col_sz.x).abs() > 0.5
            {
                self.w_spring.target = col_sz.x;
                self.h_spring.target = col_sz.y;
                self.pos_spring.set_target(slot.center());
                let need_win = compact_dock_window_rect(
                    work,
                    self.cfg.dock_edge,
                    self.cfg.dock_ratio,
                    col_sz,
                    0.0,
                );
                self.apply_window_rect(ctx, need_win);
            }
        }
    }
}
