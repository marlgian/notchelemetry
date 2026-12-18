use crate::app::state::NotchApp;
use crate::config::{save_config, DockEdge};
use crate::monitor::{enumerate_monitors, monitor_containing_point_px};
use crate::physics::{
    clamp_blob_in_work_area, compute_magnetic_snap, docked_slot_rect, nearest_edge_slot,
};
use crate::platform::{get_cursor_physical, is_escape_down, is_left_mouse_down};
use crate::ui::lerp;
use crate::window::{compact_dock_window_rect, edge_inward_dir};
use eframe::egui::{self, Pos2, Rect, Vec2};

impl NotchApp {
    pub(super) fn update_drag_state(
        &mut self,
        ctx: &egui::Context,
        mut work: Rect,
        ppp: f32,
        dt: f32,
        horiz_pill: Vec2,
        vert_pill: Vec2,
    ) -> Rect {
        // If user started dragging while expanded: wait until collapsed via spring close, then begin free-drag!
        if self.drag_pending_after_collapse {
            let primary_down = is_left_mouse_down();
            if !primary_down {
                self.drag_pending_after_collapse = false;
            } else if self.open_spring.pos < 0.18 {
                self.drag_pending_after_collapse = false;
                self.dragging_free = true;
                self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                self.prev_monitor_before_drag = self.active_monitor_id.clone();
                self.monitors = enumerate_monitors();
                self.prev_snapped_center = false;
                self.drag_ghost_rect = None;
                self.cursor_outside_work = None;
                self.drag_grab_offset = Vec2::ZERO;
                self.pos_spring.set_params_ratio(280.0, 0.62);
                self.apply_window_rect(ctx, work);
            }
        }

        // Free drag ANYWHERE on screen with magnetic edge snapping, center detent, off-screen safety & Esc cancel
        let perf_drag_override =
            self.perf.scenario.as_deref() == Some("drag") && self.perf.scenario_phase == 1;
        let capture_drag_guides =
            self.capture_scenario.as_deref() == Some("drag-guides") && self.capture_phase == 1;
        let capture_drag_anim =
            self.capture_scenario.as_deref() == Some("drag-anim") && self.capture_phase == 1;
        if self.dragging_free {
            self.apply_window_rect(ctx, work);
            let esc_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape)) || is_escape_down();
            let primary_down = perf_drag_override
                || capture_drag_guides
                || capture_drag_anim
                || is_left_mouse_down();

            if esc_pressed {
                // Cancel drag and spring back to previous dock & monitor with a small "cancelled" shake!
                self.dragging_free = false;
                self.active_snap = None;
                self.prev_snapped_center = false;
                self.cursor_outside_work = None;
                let (prev_edge, prev_ratio) = self.prev_dock_before_drag;
                let changed_mon = self.active_monitor_id != self.prev_monitor_before_drag;
                self.active_monitor_id = self.prev_monitor_before_drag.clone();
                work = self.active_monitor().work_rect_for_ppp(ppp);
                self.last_work_rect = work;
                self.cfg.dock_edge = prev_edge;
                self.cfg.dock_ratio = prev_ratio;
                let dest_rect = docked_slot_rect(
                    work,
                    prev_edge,
                    prev_ratio,
                    self.current_collapsed_size(prev_edge),
                );
                if changed_mon {
                    let need_win = compact_dock_window_rect(
                        work,
                        prev_edge,
                        prev_ratio,
                        dest_rect.size(),
                        0.0,
                    );
                    self.apply_window_rect(ctx, need_win);
                    self.pos_spring.snap_to(dest_rect.center());
                } else if self.cfg.physics_enabled {
                    self.pos_spring.set_params_ratio(230.0, 0.50);
                    self.w_spring.set_params_ratio(260.0, 0.56);
                    self.h_spring.set_params_ratio(260.0, 0.56);
                    self.pos_spring.x.impulse(280.0);
                    self.blob.poke_dir(Vec2::new(1.0, 0.0), 110.0);
                    self.landing_pending = true;
                } else {
                    self.pos_spring.set_params_ratio(280.0, 0.94);
                }
                self.pos_spring.set_target(dest_rect.center());
                self.w_spring.target = dest_rect.width();
                self.h_spring.target = dest_rect.height();
                self.r_spring.target = 16.0;
            } else if primary_down {
                let maybe_cur = if perf_drag_override {
                    let el = self.perf.scenario_start.elapsed().as_secs_f32();
                    Some(Pos2::new(
                        work.center().x + (el * 1.4).sin() * (work.width() * 0.42),
                        work.center().y + (el * 1.9).cos() * (work.height() * 0.42),
                    ))
                } else if capture_drag_guides {
                    // Position inside Right edge snap zone near center so crosshair, edge bands,
                    // RIGHT chip, CENTER chip, translucent ghost preview, goo neck, and readout chip all appear!
                    Some(Pos2::new(work.right() - 82.0, work.center().y - 10.0))
                } else if capture_drag_anim {
                    // Smooth curved arc from Top-center across center crosshair into Right-center snap zone
                    let u =
                        ((self.capture_start.elapsed().as_secs_f32() - 0.55) / 2.1).clamp(0.0, 1.0);
                    let s = u * u * (3.0 - 2.0 * u);
                    let p0 = Pos2::new(work.center().x, work.top() + 24.0);
                    let p1 = Pos2::new(
                        work.center().x + work.width() * 0.12,
                        work.center().y - 30.0,
                    );
                    let p2 = Pos2::new(work.right() - 48.0, work.center().y);
                    let inv = 1.0 - s;
                    Some(Pos2::new(
                        inv * inv * p0.x + 2.0 * inv * s * p1.x + s * s * p2.x,
                        inv * inv * p0.y + 2.0 * inv * s * p1.y + s * s * p2.y,
                    ))
                } else {
                    // Seamlessly switch active monitor when cursor crosses into another display
                    if let Some((px, py)) = get_cursor_physical() {
                        if let Some(m_idx) = monitor_containing_point_px(&self.monitors, px, py) {
                            let new_id = self.monitors[m_idx].id.clone();
                            if new_id != self.active_monitor_id {
                                self.active_monitor_id = new_id;
                                work = self.monitors[m_idx].work_rect_for_ppp(ppp);
                                self.last_work_rect = work;
                                self.active_snap = None;
                                self.drag_ghost_rect = None;
                                self.prev_snapped_center = false;
                                self.apply_window_rect(ctx, work);
                            }
                        }
                        Some(Pos2::new(px as f32 / ppp, py as f32 / ppp))
                    } else {
                        None
                    }
                };
                if let Some(screen_cur) = maybe_cur {
                    // Track if cursor leaves the primary work area (second monitor / past edge)
                    let outside = !work.contains(screen_cur);
                    self.cursor_outside_work = outside.then_some(screen_cur);
                    let raw_target = if outside {
                        Pos2::new(
                            screen_cur.x.clamp(work.left(), work.right()),
                            screen_cur.y.clamp(work.top(), work.bottom()),
                        )
                    } else {
                        screen_cur + self.drag_grab_offset
                    };

                    // Magnetic edge zones (SNAP_RADIUS = 96px)
                    let snap_opt = compute_magnetic_snap(raw_target, work, horiz_pill, vert_pill);
                    self.active_snap = snap_opt;

                    // Small haptic-feel bounce when clicking into the center detent (~4% of edge center)
                    let now_center = snap_opt.map(|m| m.snapped_center).unwrap_or(false);
                    if now_center
                        && !self.prev_snapped_center
                        && self.cfg.physics_enabled
                        && self.win_anim_enabled
                    {
                        self.scale_spring.x.impulse(0.24);
                        self.scale_spring.y.impulse(0.24);
                        if let Some(ms) = snap_opt {
                            self.blob.poke_dir(edge_inward_dir(ms.edge), 48.0);
                        }
                    }
                    self.prev_snapped_center = now_center;

                    let (pull_target, desired_pill_sz) = if let Some(ms) = snap_opt {
                        let base_pull = 0.36 * ms.strength * ms.strength;
                        let center_boost = if ms.snapped_center { 0.18 } else { 0.0 };
                        let pull = (base_pull + center_boost).min(0.62);
                        let target_c = Pos2::new(
                            lerp(raw_target.x, ms.ghost_rect.center().x, pull),
                            lerp(raw_target.y, ms.ghost_rect.center().y, pull),
                        );
                        // Animate translucent ghost sliding along edge
                        let next_ghost = if !self.win_anim_enabled {
                            ms.ghost_rect
                        } else if let Some(prev_g) = self.drag_ghost_rect {
                            let same_orient = (prev_g.width() - ms.ghost_rect.width()).abs() < 4.0;
                            if same_orient {
                                let k = (dt * 20.0).clamp(0.15, 1.0);
                                Rect::from_min_max(
                                    Pos2::new(
                                        lerp(prev_g.min.x, ms.ghost_rect.min.x, k),
                                        lerp(prev_g.min.y, ms.ghost_rect.min.y, k),
                                    ),
                                    Pos2::new(
                                        lerp(prev_g.max.x, ms.ghost_rect.max.x, k),
                                        lerp(prev_g.max.y, ms.ghost_rect.max.y, k),
                                    ),
                                )
                            } else {
                                ms.ghost_rect
                            }
                        } else {
                            ms.ghost_rect
                        };
                        self.drag_ghost_rect = Some(next_ghost);
                        (
                            clamp_blob_in_work_area(target_c, ms.ghost_rect.size(), work),
                            ms.ghost_rect.size(),
                        )
                    } else {
                        self.drag_ghost_rect = None;
                        let col = self.current_collapsed_size(self.cfg.dock_edge);
                        let clamped = clamp_blob_in_work_area(raw_target, col, work);
                        (clamped, col)
                    };

                    // Update live position readout string (tabular monospace)
                    let mon_prefix = if self.monitors.len() > 1 {
                        format!(
                            "D{} · ",
                            self.active_monitor().short_label.trim_end_matches('*')
                        )
                    } else {
                        String::new()
                    };
                    let (_, _, _, nearest_dist, _) =
                        nearest_edge_slot(pull_target, work, horiz_pill, vert_pill);
                    self.last_drag_readout = if let Some(ms) = snap_opt {
                        let edge_name = match ms.edge {
                            DockEdge::Top => "Top",
                            DockEdge::Bottom => "Bottom",
                            DockEdge::Left => "Left",
                            DockEdge::Right => "Right",
                        };
                        if ms.snapped_center {
                            format!(
                                "{}{} · center · {:>3.0}px",
                                mon_prefix, edge_name, ms.distance
                            )
                        } else {
                            format!(
                                "{}{} · {:>2.0}% · {:>3.0}px",
                                mon_prefix,
                                edge_name,
                                ms.ratio * 100.0,
                                ms.distance
                            )
                        }
                    } else {
                        format!("{}Free · {:>3.0}px", mon_prefix, nearest_dist)
                    };

                    self.pos_spring.set_params_ratio(285.0, 0.62);
                    self.pos_spring.set_target(pull_target);
                    self.w_spring.set_params_ratio(260.0, 0.60);
                    self.h_spring.set_params_ratio(260.0, 0.60);
                    self.w_spring.target = desired_pill_sz.x;
                    self.h_spring.target = desired_pill_sz.y;
                    self.r_spring.target = 16.0;
                }
            } else {
                // Released! Glide into snapped edge (or nearest edge unless allow_floating)
                self.dragging_free = false;
                self.prev_snapped_center = false;
                self.cursor_outside_work = None;
                let cur_c = self.pos_spring.pos();
                let (dest_edge, dest_ratio, dest_rect) = if let Some(ms) = self.active_snap {
                    (ms.edge, ms.ratio, ms.ghost_rect)
                } else if !self.cfg.allow_floating {
                    let (e, r, _, _, gr) = nearest_edge_slot(cur_c, work, horiz_pill, vert_pill);
                    (e, r, gr)
                } else {
                    let sz = self.current_collapsed_size(self.cfg.dock_edge);
                    (
                        self.cfg.dock_edge,
                        self.cfg.dock_ratio,
                        Rect::from_center_size(cur_c, sz),
                    )
                };

                self.active_snap = None;
                self.cfg.dock_edge = dest_edge;
                self.cfg.dock_ratio = dest_ratio;
                let active_mon = self.active_monitor();
                self.cfg.monitor_id = if active_mon.is_primary {
                    None
                } else {
                    Some(active_mon.id.clone())
                };
                save_config(&self.cfg);

                if !self.win_anim_enabled {
                    self.pos_spring.set_params_ratio(1400.0, 1.0);
                    self.w_spring.set_params_ratio(1400.0, 1.0);
                    self.h_spring.set_params_ratio(1400.0, 1.0);
                } else if self.cfg.physics_enabled {
                    self.pos_spring.set_params_ratio(220.0, 0.52);
                    self.w_spring.set_params_ratio(260.0, 0.54);
                    self.h_spring.set_params_ratio(260.0, 0.54);
                    self.landing_pending = true;
                } else {
                    self.pos_spring.set_params_ratio(280.0, 0.94);
                }
                self.pos_spring.set_target(dest_rect.center());
                self.w_spring.target = dest_rect.width();
                self.h_spring.target = dest_rect.height();
                self.r_spring.target = 16.0;
            }
        }

        // Fast fade-in (~120ms) / fade-out (~200ms) for Drag Guides overlay (static if Reduce Motion)
        if !self.cfg.show_drag_guides {
            self.drag_guide_alpha = 0.0;
        } else if !self.win_anim_enabled {
            self.drag_guide_alpha = if self.dragging_free { 1.0 } else { 0.0 };
        } else if self.dragging_free {
            self.drag_guide_alpha = (self.drag_guide_alpha + dt / 0.12).min(1.0);
        } else if self.drag_guide_alpha > 0.0 {
            self.drag_guide_alpha = (self.drag_guide_alpha - dt / 0.20).max(0.0);
            if self.drag_guide_alpha <= 0.001 {
                self.drag_guide_alpha = 0.0;
                self.drag_ghost_rect = None;
            }
        }

        work
    }
}
