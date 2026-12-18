use crate::app::state::NotchApp;
use crate::config::{
    is_desktop_shortcut_present, is_startup_enabled, save_config, DockEdge, Palette,
};
use crate::monitor::enumerate_monitors;
use crate::physics::{
    build_gooey_neck_polygon, docked_slot_rect, sample_rounded_rect_perimeter, Ripple,
    MAX_FRAME_DT, SNAP_RADIUS,
};
use crate::ui::components::draw_free_contour_stroke;
use crate::ui::dashboard::{render_header, render_telemetry};
use crate::ui::drag_guides::{draw_drag_guides, draw_offscreen_chevron};
use crate::ui::launcher::QuickLaunchState;
use crate::ui::metrics::{compute_sample_mask, pill_readout_key};
use crate::ui::pill::draw_collapsed_pill_cached;
use crate::ui::settings::render_settings;
use crate::ui::{
    dashboard_alpha_for_t, pill_alpha_for_t, request_single_repaint, snap_rect, with_alpha,
    DRAG_START_THRESHOLD, WIN_PAD,
};
use crate::window::{compact_dock_window_rect, edge_inward_dir, EXPANDED_W};
use eframe::egui::{self, Pos2, Rect, Sense, Shape, Stroke, Vec2, ViewportCommand};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

impl eframe::App for NotchApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        if !self.x11_overlay_synced {
            let first_probe = self.x11_window_id.is_none();
            if first_probe {
                self.x11_window_id = crate::platform::extract_x11_window_id(_frame);
            }
            match self.x11_window_id {
                Some(win_id) => {
                    if crate::platform::configure_x11_overlay_window(win_id)
                        || self.start_instant.elapsed() >= Duration::from_secs(2)
                    {
                        self.x11_overlay_synced = true;
                    } else if first_probe {
                        // On frame 1, eframe calls `window.set_visible(true)` in `post_rendering()`
                        // after `App::update()`. Queue `AlwaysOnTop` once on winit's own X11
                        // connection (processed right after mapping) and re-check once viewable.
                        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
                            egui::WindowLevel::AlwaysOnTop,
                        ));
                        request_single_repaint(ctx);
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                None => {
                    // Non-X11 backend (e.g. Wayland): nothing to sync or retry.
                    self.x11_overlay_synced = true;
                }
            }
        }
        let update_t0 = Instant::now();
        self.poll_loaded_icons(ctx);

        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        // First frame after sleep uses 1/120s so springs never jump on wake; clamp <= 50ms
        let dt = if self.was_animating {
            raw_dt.clamp(0.0, MAX_FRAME_DT)
        } else {
            1.0 / 120.0
        };

        let ppp = ctx.pixels_per_point().max(1.0);
        // Step any queued transparent clear-before-resize transition before painting UI:
        // - stage 1 -> stage 2: we are about to paint an empty (alpha=0) frame at the OLD size.
        // - stage 2 -> stage 0: the old framebuffer is now pure alpha=0 in DWM; apply the resize
        //   now and keep this frame empty so the next frame paints cleanly at the NEW size.
        let mut hide_for_resize = false;
        if self.resize_clear_stage == 2 {
            if let Some(target) = self.pending_win_rect.take() {
                self.commit_window_rect_now(ctx, target);
            }
            self.resize_clear_stage = 0;
            hide_for_resize = true;
        }
        let work = self.sync_overlay_window(ctx, ppp, now);

        self.update_selftest(ctx, work, now);

        // Pull watcher state (outside-click dismiss, click-through flag, fullscreen state)
        let mut desired_passthrough = self.passthrough_applied;
        let mut trigger_dismiss = false;
        let mut fullscreen_active = false;
        if let Ok(mut st) = self.shared.0.lock() {
            desired_passthrough = st.want_passthrough;
            fullscreen_active = st.fullscreen_active;
            if st.dismiss_requested {
                st.dismiss_requested = false;
                if !self.pinned_open && !self.show_settings && !self.dialog_open {
                    trigger_dismiss = true;
                }
            }
        }

        let Some(work) = self.handle_tray_and_fullscreen(ctx, work, ppp, now, fullscreen_active)
        else {
            return;
        };

        if trigger_dismiss && !self.hidden_for_fullscreen {
            self.request_close(ctx, work, "outside_click");
        }

        // Refresh telemetry snapshot ONLY when a new 1 Hz sample arrived (skipped in --demo-fixed synthetic mode)
        let fast_anim = !self.w_spring.is_settled() || !self.h_spring.is_settled();
        let telem_ver = self.telemetry.version.load(Ordering::Relaxed);
        if !self.demo_fixed && !fast_anim && telem_ver != self.cached_telem_version {
            if let Some(fresh) = self.telemetry.try_snapshot() {
                self.cached_telem_version = telem_ver;
                self.cached_telemetry = fresh;
            }
        }

        let snap = self.cached_telemetry.latest.clone();
        let pal = Palette::from_config(&self.cfg);
        let horiz_pill = self.current_collapsed_size(DockEdge::Top);
        let vert_pill = self.current_collapsed_size(DockEdge::Left);

        self.sync_target_sizes(ctx, work);
        let work = self.update_drag_state(ctx, work, ppp, dt, horiz_pill, vert_pill);
        self.step_springs_and_landing(dt);

        // Compute current spring-animated rect (anchored cleanly on docked bezel when not dragging)
        let raw_w = self.w_spring.pos.max(24.0);
        let raw_h = self.h_spring.pos.max(20.0);
        let docked_now =
            !self.dragging_free && !self.landing_pending && self.pos_spring.is_settled();

        let elapsed_total = self.start_instant.elapsed().as_secs_f32();
        let center_with_lean = self.pos_spring.pos() + self.hover_lean.pos().to_vec2();
        let raw_blob_screen = if docked_now {
            // Keep screen-bezel edge pixel-flush when settled on an edge
            let r = Rect::from_center_size(center_with_lean, Vec2::new(raw_w, raw_h));
            match self.cfg.dock_edge {
                DockEdge::Top => {
                    Rect::from_min_size(Pos2::new(r.left(), work.top()), Vec2::new(raw_w, raw_h))
                }
                DockEdge::Bottom => Rect::from_min_size(
                    Pos2::new(r.left(), work.bottom() - raw_h),
                    Vec2::new(raw_w, raw_h),
                ),
                DockEdge::Left => {
                    Rect::from_min_size(Pos2::new(work.left(), r.top()), Vec2::new(raw_w, raw_h))
                }
                DockEdge::Right => Rect::from_min_size(
                    Pos2::new(work.right() - raw_w, r.top()),
                    Vec2::new(raw_w, raw_h),
                ),
            }
        } else {
            Rect::from_center_size(center_with_lean, Vec2::new(raw_w, raw_h))
        };
        let win_off = self.win_rect.min.to_vec2();
        let blob_rect = snap_rect(raw_blob_screen.translate(-win_off), ppp);
        let corner_r = self.r_spring.pos.max(6.0);
        let anchor_edge = if self.dragging_free || self.landing_pending {
            None
        } else {
            Some(self.cfg.dock_edge)
        };

        // Fixed 48-point corner-weighted perimeter while wobbling/dragging;
        // exact rigid plain rounded rect once all springs & blob settle to rest!
        let blob_settled_now = self.blob.is_settled();
        let use_exact_rect = !self.cfg.physics_enabled || (blob_settled_now && !self.dragging_free);
        let (rest_pts, anchor_weights) = if use_exact_rect {
            (Vec::new(), Vec::new())
        } else {
            sample_rounded_rect_perimeter(blob_rect, anchor_edge, corner_r)
        };
        if self.cfg.physics_enabled && !blob_settled_now {
            self.blob.step(dt, &anchor_weights);
        } else if !self.cfg.physics_enabled {
            self.blob.settle_if_close();
        }

        // Snap cleanly to rest once within 0.05px and 0.05px/s so settled panel/pill is a rigid rounded rect
        let settled = !self.dragging_free
            && !self.drag_pending_after_collapse
            && self.drag_guide_alpha <= 0.005
            && self.settle_all_if_close();
        if settled && !self.target_open {
            if self.show_settings {
                self.show_settings = false;
            }
            if self.fullscreen_override && fullscreen_active {
                // User opened from tray during fullscreen and now collapsed it: tuck back into tray
                self.fullscreen_override = false;
                request_single_repaint(ctx);
            }
            if let Some(t0) = self.close_session_start.take() {
                let ms = t0.elapsed().as_secs_f32() * 1000.0;
                self.debug_log_lines.push(format!(
                    "CLOSE_SETTLED ms={:.1} updates={} open={:.4} w={:.1} h={:.1}",
                    ms,
                    self.close_update_counter,
                    self.open_spring.pos,
                    self.w_spring.pos,
                    self.h_spring.pos
                ));
            }
            if self.quit_after_close {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            // Schedule compact shrink 1 frame after settling (so final frame paints cleanly first)
            let target_col_win = compact_dock_window_rect(
                work,
                self.cfg.dock_edge,
                self.cfg.dock_ratio,
                self.current_collapsed_size(self.cfg.dock_edge),
                0.0,
            );
            let needs_shrink = (self.win_rect.width() - target_col_win.width()).abs() > 1.0
                || (self.win_rect.height() - target_col_win.height()).abs() > 1.0;
            if needs_shrink && self.compact_shrink_at.is_none() {
                self.compact_shrink_at = Some(now + Duration::from_millis(20));
            }
        } else if let Some(t0) = self.close_session_start {
            self.close_update_counter += 1;
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.debug_log_lines.push(format!(
                "CLOSE_FRAME #{} ms={:.1} open={:.4} w={:.1} h={:.1}",
                self.close_update_counter,
                ms,
                self.open_spring.pos,
                self.w_spring.pos,
                self.h_spring.pos
            ));
        }

        let dot_color = match snap.temp_c {
            Some(t) if t >= 85.0 => pal.semantic_crit,
            Some(t) if t >= 72.0 => pal.semantic_warn,
            _ => pal.semantic_ok,
        };

        let open_t = self.open_spring.pos.clamp(0.0, 1.0);
        let pill_alpha = pill_alpha_for_t(open_t);
        let body_alpha = dashboard_alpha_for_t(open_t);

        let local_work = work.translate(-win_off);
        let mut hit_local_rect = blob_rect;
        if self.resize_clear_stage == 1 {
            hide_for_resize = true;
            self.resize_clear_stage = 2;
        }

        let paint_empty = hide_for_resize || self.hidden_for_fullscreen;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                if paint_empty {
                    return;
                }
                // === 1. DRAG GUIDES ("NEVER GET LOST") & MAGNETIC SNAP OVERLAY ===
                if self.cfg.show_drag_guides && self.drag_guide_alpha > 0.005 {
                    let ghost_local = self.drag_ghost_rect.map(|r| r.translate(-win_off));
                    draw_drag_guides(
                        ui.painter(),
                        local_work,
                        blob_rect,
                        self.active_snap,
                        ghost_local,
                        &self.last_drag_readout,
                        self.drag_guide_alpha,
                        self.cfg.guide_intensity,
                        self.win_anim_enabled,
                        elapsed_total,
                        &pal,
                    );
                }

                // Off-screen cursor chevron pointing toward cursor when dragged outside work area
                if self.dragging_free {
                    if let Some(out_cur) = self.cursor_outside_work {
                        draw_offscreen_chevron(
                            ui.painter(),
                            local_work,
                            out_cur - win_off,
                            &pal,
                            self.drag_guide_alpha.max(0.85),
                        );
                    }
                    if let Some(ms) = self.active_snap {
                        // Stretching metaball-style gooey neck toward magnetic edge
                        if self.cfg.physics_enabled {
                            if let Some(neck) = build_gooey_neck_polygon(
                                blob_rect,
                                ms.edge,
                                local_work,
                                SNAP_RADIUS,
                            ) {
                                ui.painter().add(Shape::convex_polygon(
                                    neck,
                                    pal.bg_window,
                                    Stroke::NONE,
                                ));
                            }
                        }
                    }
                } else if self.cfg.physics_enabled && !self.pos_spring.is_settled() {
                    // Gooey neck during elastic release/landing onto the target edge
                    if let Some(neck) = build_gooey_neck_polygon(
                        blob_rect,
                        self.cfg.dock_edge,
                        local_work,
                        SNAP_RADIUS * 0.85,
                    ) {
                        ui.painter()
                            .add(Shape::convex_polygon(neck, pal.bg_window, Stroke::NONE));
                    }
                }

                // === 2. SOFT-BODY GOOEY BLOB SHELL (exact rigid rounded rect when settled) ===
                let shell_pts = self.build_shell_points(
                    blob_rect,
                    anchor_edge,
                    corner_r,
                    use_exact_rect,
                    &rest_pts,
                    &anchor_weights,
                );

                // Compute tight bounding box for accurate WS_EX_TRANSPARENT hit-testing
                let mut bb = blob_rect;
                for &p in &shell_pts {
                    bb.extend_with(p);
                }
                hit_local_rect = bb.expand(6.0);

                let border_col = if self.dragging_free {
                    with_alpha(pal.accent, 0.85)
                } else {
                    pal.hairline(0.85)
                };

                // Filled anti-aliased shell with Stroke::NONE (prevents mitered corner spikes!)
                ui.painter().add(Shape::convex_polygon(
                    shell_pts.clone(),
                    pal.bg_window,
                    Stroke::NONE,
                ));
                // Free-edge 1px border (skips flush docked bezel so zero corner sliver ever appears!)
                draw_free_contour_stroke(
                    ui.painter(),
                    &shell_pts,
                    blob_rect,
                    anchor_edge,
                    Stroke::new(1.0_f32, border_col),
                );

                // Subtle 1px top inner highlight only when top edge is free (never over Top bezel corners)
                if anchor_edge != Some(DockEdge::Top) {
                    let hl_inset = corner_r.min(blob_rect.width() * 0.3);
                    ui.painter().line_segment(
                        [
                            Pos2::new(blob_rect.left() + hl_inset, blob_rect.top() + 1.0),
                            Pos2::new(blob_rect.right() - hl_inset, blob_rect.top() + 1.0),
                        ],
                        Stroke::new(1.0_f32, pal.top_highlight(0.8)),
                    );
                }

                // Expanding accent ripple rings (click release & landing feedback)
                for rip in &self.ripples {
                    let a = rip.alpha();
                    if a > 0.01 {
                        ui.painter().circle_stroke(
                            rip.center - win_off,
                            rip.radius,
                            Stroke::new(1.6_f32, with_alpha(pal.accent, a)),
                        );
                    }
                }

                // === 3. COLLAPSED PILL INTERACTION & RENDER ===
                let active_edge = self
                    .active_snap
                    .map(|s| s.edge)
                    .unwrap_or(self.cfg.dock_edge);
                let col_sz = self.current_collapsed_size(active_edge);
                let fixed_pill_rect = if self.dragging_free || self.landing_pending {
                    Rect::from_center_size(blob_rect.center(), col_sz)
                } else {
                    snap_rect(
                        docked_slot_rect(
                            local_work,
                            self.cfg.dock_edge,
                            self.cfg.dock_ratio,
                            col_sz,
                        ),
                        ppp,
                    )
                };

                if pill_alpha > 0.01 {
                    self.handle_pill_interaction(
                        ui,
                        ctx,
                        work,
                        blob_rect,
                        anchor_edge,
                        corner_r,
                        &rest_pts,
                        win_off,
                        now,
                    );

                    let pill_painter = ui.painter().with_clip_rect(blob_rect.shrink(2.0));
                    draw_collapsed_pill_cached(
                        &pill_painter,
                        &mut self.pill_cache,
                        fixed_pill_rect,
                        active_edge,
                        &snap,
                        &self.cfg.pill_metrics,
                        dot_color,
                        &pal,
                        pill_alpha,
                    );
                }

                // === 4. CRISP UNWARPED EXPANDED DASHBOARD (skipped completely when collapsed!) ===
                if body_alpha > 0.005 {
                    let exp_sz = self.current_expanded_size();
                    let panel_rect = snap_rect(
                        docked_slot_rect(
                            local_work,
                            self.cfg.dock_edge,
                            self.cfg.dock_ratio,
                            exp_sz,
                        ),
                        ppp,
                    );
                    let content_rect = Rect::from_min_size(
                        Pos2::new(panel_rect.left() + WIN_PAD, panel_rect.top() + WIN_PAD),
                        Vec2::new(EXPANDED_W - WIN_PAD * 2.0, exp_sz.y - WIN_PAD * 2.0),
                    );

                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
                    child.set_clip_rect(blob_rect.shrink(6.0));

                    let hdr_action = render_header(
                        &mut child,
                        ctx,
                        content_rect.width(),
                        self.cfg.dock_edge,
                        self.show_settings,
                        self.pinned_open,
                        self.drag_pending_after_collapse,
                        dot_color,
                        &pal,
                        open_t,
                        win_off,
                    );
                    if let Some(c) = hdr_action.header_clicked {
                        if self.cfg.physics_enabled {
                            self.ripples.push(Ripple::new(c, 6.0, 44.0, 0.28));
                        }
                        self.request_close(ctx, work, "header_click");
                    } else if hdr_action.start_drag_collapse {
                        // Collapse with springy animation first, then transition to free drag!
                        self.drag_pending_after_collapse = true;
                        self.request_close(ctx, work, "drag_while_expanded");
                    }
                    if hdr_action.toggle_settings {
                        self.show_settings = !self.show_settings;
                        if self.show_settings {
                            self.startup_enabled = is_startup_enabled();
                            self.desktop_icon_enabled = is_desktop_shortcut_present();
                            self.monitors = enumerate_monitors();
                        }
                        if self.cfg.physics_enabled {
                            self.blob
                                .poke_dir(edge_inward_dir(self.cfg.dock_edge), 55.0);
                        }
                    }
                    if hdr_action.toggle_pin {
                        self.pinned_open = !self.pinned_open;
                    }
                    if let Some(c) = hdr_action.collapse_clicked {
                        if self.cfg.physics_enabled {
                            self.ripples.push(Ripple::new(c, 6.0, 38.0, 0.28));
                        }
                        self.request_close(ctx, work, "collapse_chevron");
                    }
                    if hdr_action.quit_clicked {
                        self.quit_after_close = true;
                        self.request_close(ctx, work, "close_x");
                    }

                    child.add_space(12.0);

                    if self.show_settings {
                        let has_battery = self.cached_telemetry.latest.battery.is_some();
                        let act = render_settings(
                            &mut child,
                            ctx,
                            content_rect.width(),
                            &mut self.cfg,
                            &self.monitors,
                            &self.active_monitor_id,
                            has_battery,
                            &mut self.startup_enabled,
                            &mut self.desktop_icon_enabled,
                            &pal,
                            open_t,
                        );
                        if act.metrics_changed {
                            self.pill_cache.key.clear();
                            if let Ok(mut st) = self.shared.0.lock() {
                                st.pill_metrics = self.cfg.pill_metrics;
                                st.last_pill_key = pill_readout_key(
                                    &self.cached_telemetry.latest,
                                    &self.cfg.pill_metrics,
                                );
                            }
                        }
                        if let Some((mon_id, is_primary)) = act.move_to_monitor {
                            self.move_to_monitor(ctx, mon_id, is_primary);
                        }
                        if act.reset_position {
                            self.reset_position_to_top_center(ctx, work);
                        }
                        if act.auto_hide_changed {
                            if let Ok(mut st) = self.shared.0.lock() {
                                st.auto_hide_fullscreen = self.cfg.auto_hide_fullscreen;
                                if !self.cfg.auto_hide_fullscreen {
                                    st.fullscreen_active = false;
                                }
                            }
                        }
                    } else {
                        let cpu_history = self.cached_telemetry.cpu_history.clone();
                        let mut launcher_state = QuickLaunchState {
                            shortcuts: &mut self.cfg.shortcuts,
                            icon_cache: &mut self.icon_cache,
                            icon_loader: &self.icon_loader,
                            physics_enabled: self.cfg.physics_enabled,
                            win_offset: self.win_rect.min.to_vec2(),
                            ripples: &mut self.ripples,
                            dialog_open: &mut self.dialog_open,
                        };
                        if render_telemetry(
                            &mut child,
                            ctx,
                            content_rect.width(),
                            &snap,
                            &cpu_history,
                            self.cached_telem_version,
                            &mut self.chart_cache,
                            &mut launcher_state,
                            &pal,
                            open_t,
                        ) {
                            save_config(&self.cfg);
                        }
                    }
                }
            });

        // Update shared geometry & state for Condvar-sleeping watcher thread
        let hit_screen_rect = hit_local_rect.translate(win_off);

        let drag_guide_fading = self.cfg.show_drag_guides
            && self.win_anim_enabled
            && ((self.dragging_free && self.drag_guide_alpha < 0.999)
                || (!self.dragging_free && self.drag_guide_alpha > 0.001));

        // Interaction-driven animations ONLY (zero idle/ambient wake-ups!)
        let interactive_anim = !self.hidden_for_fullscreen
            && (!self.pos_spring.is_settled()
                || !self.w_spring.is_settled()
                || !self.h_spring.is_settled()
                || !self.r_spring.is_settled()
                || !self.open_spring.is_settled()
                || !self.scale_spring.is_settled()
                || !self.hover_lean.is_settled()
                || !self.blob.is_settled()
                || !self.ripples.is_empty()
                || self.dragging_free
                || self.drag_pending_after_collapse
                || self.landing_pending
                || drag_guide_fading
                || self.compact_shrink_at.is_some()
                || self.resize_clear_stage > 0
                || hide_for_resize);

        self.was_animating = interactive_anim;
        self.anim_active.store(interactive_anim, Ordering::Relaxed);
        if self.hidden_for_fullscreen {
            self.telemetry.set_sample_mask(0);
        } else {
            self.telemetry.set_sample_mask(compute_sample_mask(
                self.target_open,
                &self.cfg.pill_metrics,
            ));
        }

        // Determine if OS window has transparent margins around the blob (needs passthrough tracking)
        let has_transparent_margin = (self.win_rect.width() - blob_rect.width()).abs() > 2.0
            || (self.win_rect.height() - blob_rect.height()).abs() > 2.0;

        let mut should_notify_watcher = false;
        if let Ok(mut st) = self.shared.0.lock() {
            let prev_watch = st.is_open || st.dragging || st.needs_passthrough_watch;
            st.work_rect = work;
            st.hit_rect = hit_screen_rect;
            st.is_open = self.target_open && self.open_spring.pos > 0.5;
            st.pinned = self.pinned_open || self.show_settings || self.dialog_open;
            st.in_settings = self.show_settings || self.dialog_open;
            st.dragging = self.dragging_free || self.drag_pending_after_collapse;
            st.needs_passthrough_watch = !self.hidden_for_fullscreen
                && has_transparent_margin
                && !st.dragging
                && !st.in_settings;
            if self.hidden_for_fullscreen {
                st.is_open = false;
                st.dragging = false;
                st.want_passthrough = true;
                desired_passthrough = true;
            } else if st.dragging || st.in_settings || !has_transparent_margin {
                st.want_passthrough = false;
                desired_passthrough = false;
            }
            let next_watch =
                st.is_open || st.dragging || st.needs_passthrough_watch || interactive_anim;
            if next_watch && !prev_watch {
                should_notify_watcher = true;
            }
        }
        if should_notify_watcher {
            self.wake_watcher();
        }

        // Apply WS_EX_TRANSPARENT click-through ONLY when target state actually changes
        if desired_passthrough != self.passthrough_applied {
            self.passthrough_applied = desired_passthrough;
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(desired_passthrough));
        }

        // Strict repaint discipline: ZERO repaints when resting (only the 1 Hz telemetry tick wakes UI!)
        if interactive_anim {
            self.perf.repaint_calls += 1;
            let frame_ms = if self.resize_clear_stage > 0 || hide_for_resize {
                1
            } else if self.dragging_free {
                33
            } else {
                16
            };
            let rem = Duration::from_millis(frame_ms).saturating_sub(update_t0.elapsed());
            if rem.is_zero() {
                request_single_repaint(ctx);
            } else {
                ctx.request_repaint_after(rem);
            }
        }

        self.update_capture_scenario(ctx, work, raw_blob_screen, ppp);
        self.update_perf_scenario(ctx, work, ppp);
        self.log_perf_tick(update_t0);
    }
}

impl NotchApp {
    #[allow(clippy::too_many_arguments)]
    fn handle_pill_interaction(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        work: Rect,
        blob_rect: Rect,
        anchor_edge: Option<DockEdge>,
        corner_r: f32,
        rest_pts: &[Pos2],
        win_off: Vec2,
        now: Instant,
    ) {
        let pill_resp = ui.interact(
            blob_rect,
            ui.id().with("collapsed_pill"),
            Sense::click_and_drag(),
        );

        // Hover enter subtle lean toward cursor
        let hovered = pill_resp.hovered();
        if self.cfg.physics_enabled {
            if hovered && !self.dragging_free {
                if let Some(hp) = pill_resp.hover_pos() {
                    let raw_d = hp - blob_rect.center();
                    let len = raw_d.length();
                    let d = if len > 40.0 {
                        raw_d / len
                    } else {
                        raw_d / 40.0
                    };
                    self.hover_lean.set_target(Pos2::new(d.x * 2.5, d.y * 2.5));
                    if !self.was_hovered && !rest_pts.is_empty() {
                        self.blob.poke_at(rest_pts, hp, d * 55.0, 50.0);
                    } else if !self.was_hovered {
                        self.blob.poke_dir(d, 48.0);
                    }
                }
            } else {
                self.hover_lean.set_target(Pos2::ZERO);
            }
        }
        self.was_hovered = hovered;

        // Press squash (~0.94 scale + local dent inward at press point)
        if pill_resp.is_pointer_button_down_on() && !self.dragging_free {
            if !self.press_down_on_blob && self.cfg.physics_enabled {
                self.press_down_on_blob = true;
                self.scale_spring.set_target(Pos2::new(0.94, 0.94));
                if let Some(pp) = pill_resp.interact_pointer_pos() {
                    let (rp, _) = sample_rounded_rect_perimeter(blob_rect, anchor_edge, corner_r);
                    self.blob.dent_at(&rp, blob_rect.center(), pp, 110.0);
                }
            }
        } else if self.press_down_on_blob {
            self.press_down_on_blob = false;
            self.scale_spring.set_target(Pos2::new(1.0, 1.0));
        }

        // Start free-drag only after moving past threshold (so normal clicks never snap!)
        if pill_resp.dragged() && !self.dragging_free && pill_resp.drag_delta().length() > 0.5 {
            if let (Some(origin), Some(cur)) = (
                ctx.input(|i| i.pointer.press_origin()),
                pill_resp.interact_pointer_pos(),
            ) {
                if (cur - origin).length() >= DRAG_START_THRESHOLD {
                    self.dragging_free = true;
                    self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                    self.prev_monitor_before_drag = self.active_monitor_id.clone();
                    self.monitors = enumerate_monitors();
                    self.prev_snapped_center = false;
                    self.drag_ghost_rect = None;
                    self.cursor_outside_work = None;
                    self.press_down_on_blob = false;
                    self.scale_spring.set_target(Pos2::new(1.0, 1.0));
                    self.drag_grab_offset = blob_rect.center() - cur;
                    self.apply_window_rect(ctx, work);
                }
            }
        } else if pill_resp.double_clicked() && !self.dragging_free {
            // Double-click pill springs it back to Top-center!
            self.last_pill_click = None;
            self.reset_position_to_top_center(ctx, work);
        } else if pill_resp.clicked() && !self.dragging_free {
            let is_dbl = self
                .last_pill_click
                .map(|t| now.duration_since(t) <= Duration::from_millis(340))
                .unwrap_or(false);
            if is_dbl {
                self.last_pill_click = None;
                self.request_close(ctx, work, "double_click_reset");
                self.reset_position_to_top_center(ctx, work);
            } else {
                self.last_pill_click = Some(now);
                // Release bounce + accent ripple + spring open!
                if self.cfg.physics_enabled {
                    self.scale_spring.set_target(Pos2::new(1.0, 1.0));
                    self.scale_spring.x.impulse(0.65);
                    self.scale_spring.y.impulse(0.65);
                    let rip_c = pill_resp
                        .interact_pointer_pos()
                        .unwrap_or_else(|| blob_rect.center())
                        + win_off;
                    self.ripples.push(Ripple::new(rip_c, 8.0, 56.0, 0.34));
                }
                self.request_open(ctx, work);
            }
        }
    }
}
