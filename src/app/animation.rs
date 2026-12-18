use crate::app::state::{NotchApp, SpringTargetPos};
use crate::config::DockEdge;
use crate::physics::{build_exact_rounded_rect, docked_slot_rect, Ripple};
use crate::window::{compact_dock_window_rect, edge_inward_dir};
use eframe::egui::{self, Pos2, Rect, Vec2};
use std::sync::atomic::Ordering;
use std::time::Instant;

impl NotchApp {
    /// Unified animated open path (only sets spring TARGETS — never snaps unless Windows Reduce Motion is on).
    pub(super) fn request_open(&mut self, ctx: &egui::Context, work: Rect) {
        self.target_open = true;
        self.quit_after_close = false;
        self.close_session_start = None;
        self.compact_shrink_at = None;

        let exp_sz = self.current_expanded_size();
        // Ensure OS window covers the expanded panel + overshoot margin before spring launches
        let need_win =
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz, 44.0);
        self.apply_window_rect(ctx, need_win);

        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz);

        if !self.win_anim_enabled {
            // Windows Reduce Motion: shorten/skip spring bounce
            self.w_spring.set_params_ratio(1400.0, 1.0);
            self.h_spring.set_params_ratio(1400.0, 1.0);
            self.r_spring.set_params_ratio(1400.0, 1.0);
            self.pos_spring.set_params_ratio(1400.0, 1.0);
            self.open_spring.set_params_ratio(1400.0, 1.0);
        } else if self.cfg.physics_enabled {
            // Different axis stiffness so leading axis spreads first, other lags & overshoots (~12-15%)
            match self.cfg.dock_edge {
                DockEdge::Top | DockEdge::Bottom => {
                    self.w_spring.set_params_ratio(310.0, 0.52);
                    self.h_spring.set_params_ratio(225.0, 0.56);
                }
                DockEdge::Left | DockEdge::Right => {
                    self.h_spring.set_params_ratio(310.0, 0.52);
                    self.w_spring.set_params_ratio(225.0, 0.56);
                }
            }
            self.r_spring.set_params_ratio(240.0, 0.58);
            self.pos_spring.set_params_ratio(255.0, 0.58);
            self.open_spring.set_params_ratio(240.0, 0.70);
            self.blob
                .poke_dir(edge_inward_dir(self.cfg.dock_edge), 125.0);
        } else {
            self.w_spring.set_params_ratio(280.0, 0.94);
            self.h_spring.set_params_ratio(280.0, 0.94);
            self.r_spring.set_params_ratio(280.0, 0.94);
            self.pos_spring.set_params_ratio(280.0, 0.94);
            self.open_spring.set_params_ratio(280.0, 0.94);
        }

        self.w_spring.target = exp_sz.x;
        self.h_spring.target = exp_sz.y;
        self.r_spring.target = 20.0;
        self.pos_spring.set_target(slot.center());
        self.open_spring.target = 1.0;

        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    /// ONE unified animated close path for ALL close triggers (pill/header click, collapse chevron,
    /// close X, outside-click dismiss, and drag-while-expanded).
    pub(super) fn request_close(&mut self, ctx: &egui::Context, work: Rect, reason: &str) {
        if !self.target_open && self.open_spring.target <= 0.001 {
            return;
        }
        self.target_open = false;
        self.pinned_open = false;

        let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);

        if !self.win_anim_enabled {
            // Windows Reduce Motion: shorten/skip spring bounce
            self.w_spring.set_params_ratio(1400.0, 1.0);
            self.h_spring.set_params_ratio(1400.0, 1.0);
            self.r_spring.set_params_ratio(1400.0, 1.0);
            self.pos_spring.set_params_ratio(1400.0, 1.0);
            self.open_spring.set_params_ratio(1400.0, 1.0);
        } else if self.cfg.physics_enabled {
            // Quick gulp: stiffer & nicely damped (~2-4% overshoot so height dips softly to ~23px, never negative!)
            match self.cfg.dock_edge {
                DockEdge::Top | DockEdge::Bottom => {
                    self.h_spring.set_params_ratio(320.0, 0.78);
                    self.w_spring.set_params_ratio(270.0, 0.68);
                }
                DockEdge::Left | DockEdge::Right => {
                    self.w_spring.set_params_ratio(320.0, 0.78);
                    self.h_spring.set_params_ratio(270.0, 0.68);
                }
            }
            self.r_spring.set_params_ratio(300.0, 0.74);
            self.pos_spring.set_params_ratio(300.0, 0.76);
            self.open_spring.set_params_ratio(300.0, 0.80);
            self.blob
                .poke_dir(-edge_inward_dir(self.cfg.dock_edge), 95.0);
        } else {
            self.w_spring.set_params_ratio(320.0, 0.94);
            self.h_spring.set_params_ratio(320.0, 0.94);
            self.r_spring.set_params_ratio(320.0, 0.94);
            self.pos_spring.set_params_ratio(320.0, 0.94);
            self.open_spring.set_params_ratio(320.0, 0.94);
        }

        self.w_spring.target = col_sz.x;
        self.h_spring.target = col_sz.y;
        self.r_spring.target = 16.0;
        self.pos_spring.set_target(slot.center());
        self.open_spring.target = 0.0;

        if self.debug_anim {
            self.close_session_start = Some(Instant::now());
            self.close_update_counter = 0;
            self.debug_log_lines.push(format!(
                "CLOSE_START reason={} open={:.4} w={:.1} h={:.1}",
                reason, self.open_spring.pos, self.w_spring.pos, self.h_spring.pos
            ));
        }

        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    pub(super) fn step_springs_and_landing(&mut self, dt: f32) {
        // Advance all interaction-driven springs at fixed 1/240s substeps
        self.pos_spring.step(dt);
        self.w_spring.step(dt);
        self.h_spring.step(dt);
        self.r_spring.step(dt);
        self.open_spring.step(dt);
        self.scale_spring.step(dt);
        self.hover_lean.step(dt);

        // Landing thud squash + ripple when free-drag release arrives at docked edge
        if self.landing_pending && !self.dragging_free {
            let dist_to_slot =
                (self.pos_spring.pos() - self.pos_spring.x.target_pos(&self.pos_spring.y)).length();
            if dist_to_slot < 10.0 {
                self.landing_pending = false;
                if self.cfg.physics_enabled && self.win_anim_enabled {
                    let inward = edge_inward_dir(self.cfg.dock_edge);
                    // Squash against the edge on landing
                    if inward.y.abs() > 0.5 {
                        self.scale_spring.x.impulse(0.65);
                        self.scale_spring.y.impulse(-0.75);
                    } else {
                        self.scale_spring.x.impulse(-0.75);
                        self.scale_spring.y.impulse(0.65);
                    }
                    self.blob.poke_dir(-inward, 140.0);
                    let r_max = self.w_spring.pos.max(self.h_spring.pos) * 0.45;
                    self.ripples
                        .push(Ripple::new(self.pos_spring.pos(), 10.0, r_max, 0.36));
                }
            }
        }

        // Advance ripples
        self.ripples.retain_mut(|rip| rip.step(dt));
    }

    pub(super) fn build_shell_points(
        &self,
        blob_rect: Rect,
        anchor_edge: Option<DockEdge>,
        corner_r: f32,
        use_exact_rect: bool,
        rest_pts: &[Pos2],
        anchor_weights: &[f32],
    ) -> Vec<Pos2> {
        let scale_vec = Vec2::new(self.scale_spring.x.pos, self.scale_spring.y.pos);
        let drag_vel = if self.cfg.physics_enabled && (self.dragging_free || self.landing_pending) {
            self.pos_spring.vel()
        } else {
            Vec2::ZERO
        };

        if use_exact_rect {
            let scaled_rect =
                if (scale_vec.x - 1.0).abs() > 0.001 || (scale_vec.y - 1.0).abs() > 0.001 {
                    let w = (blob_rect.width() * scale_vec.x).max(16.0);
                    let h = (blob_rect.height() * scale_vec.y).max(16.0);
                    match anchor_edge {
                        Some(DockEdge::Top) => Rect::from_min_size(
                            Pos2::new(blob_rect.center().x - w * 0.5, blob_rect.top()),
                            Vec2::new(w, h),
                        ),
                        Some(DockEdge::Bottom) => Rect::from_min_size(
                            Pos2::new(blob_rect.center().x - w * 0.5, blob_rect.bottom() - h),
                            Vec2::new(w, h),
                        ),
                        Some(DockEdge::Left) => Rect::from_min_size(
                            Pos2::new(blob_rect.left(), blob_rect.center().y - h * 0.5),
                            Vec2::new(w, h),
                        ),
                        Some(DockEdge::Right) => Rect::from_min_size(
                            Pos2::new(blob_rect.right() - w, blob_rect.center().y - h * 0.5),
                            Vec2::new(w, h),
                        ),
                        None => Rect::from_center_size(blob_rect.center(), Vec2::new(w, h)),
                    }
                } else {
                    blob_rect
                };
            build_exact_rounded_rect(scaled_rect, anchor_edge, corner_r)
        } else {
            let mut pts = self.blob.build_deformed_points(
                rest_pts,
                anchor_weights,
                blob_rect.center(),
                scale_vec,
                drag_vel,
                2,
            );
            // Prevent Catmull-Rom / wobble overshoot outside the docked bezel plane
            if let Some(edge) = anchor_edge {
                for p in &mut pts {
                    match edge {
                        DockEdge::Top => p.y = p.y.max(blob_rect.top()),
                        DockEdge::Bottom => p.y = p.y.min(blob_rect.bottom()),
                        DockEdge::Left => p.x = p.x.max(blob_rect.left()),
                        DockEdge::Right => p.x = p.x.min(blob_rect.right()),
                    }
                }
            }
            pts
        }
    }
}
