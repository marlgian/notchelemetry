use crate::config::{
    save_config, set_desktop_shortcut, set_startup_enabled, AppConfig, GuideIntensity, Palette,
    ThemeMode,
};
use crate::monitor::MonitorInfo;
use crate::ui::components::{
    draw_animated_toggle_row, draw_circle_color_picker, draw_metric_toggle_chip,
    draw_segmented_control, draw_tonal_card,
};
use crate::ui::themes::{font_semibold, THEME_PRESETS};
use crate::ui::{smoothstep, with_alpha, CARD_GAP, CARD_PAD};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2,
};

#[derive(Default)]
pub(crate) struct SettingsAction {
    pub(crate) metrics_changed: bool,
    pub(crate) move_to_monitor: Option<(String, bool)>,
    pub(crate) reset_position: bool,
    pub(crate) auto_hide_changed: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_settings(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    width: f32,
    cfg: &mut AppConfig,
    monitors: &[MonitorInfo],
    active_monitor_id: &str,
    has_battery: bool,
    startup_enabled: &mut bool,
    desktop_icon_enabled: &mut bool,
    pal: &Palette,
    anim_t: f32,
) -> SettingsAction {
    let mut action = SettingsAction::default();
    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(ui, |ui| {
            action = render_settings_body(
                ui,
                ctx,
                width,
                cfg,
                monitors,
                active_monitor_id,
                has_battery,
                startup_enabled,
                desktop_icon_enabled,
                pal,
                anim_t,
            );
        });
    action
}

#[allow(clippy::too_many_arguments)]
fn render_settings_body(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    width: f32,
    cfg: &mut AppConfig,
    monitors: &[MonitorInfo],
    active_monitor_id: &str,
    has_battery: bool,
    startup_enabled: &mut bool,
    desktop_icon_enabled: &mut bool,
    pal: &Palette,
    anim_t: f32,
) -> SettingsAction {
    let mut action = SettingsAction::default();
    let stag = |start: f32, end: f32| -> (f32, f32) {
        let a = smoothstep(start, end, anim_t);
        (a, (1.0 - a) * 6.0)
    };

    // === 1. APPEARANCE CARD ===
    let (app_a, app_slide) = stag(0.22, 0.64);
    let theme_h = if cfg.theme_mode == ThemeMode::Custom {
        196.0
    } else {
        96.0
    };
    let (theme_rect, _) = ui.allocate_exact_size(Vec2::new(width, theme_h), Sense::hover());

    if app_a > 0.01 {
        let theme_rect = theme_rect.translate(Vec2::new(0.0, app_slide));
        draw_tonal_card(ui.painter(), theme_rect, pal, app_a);

        ui.painter().text(
            Pos2::new(theme_rect.left() + CARD_PAD, theme_rect.top() + 12.0),
            Align2::LEFT_TOP,
            "APPEARANCE",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, app_a),
        );

        let track_rect = Rect::from_min_size(
            Pos2::new(theme_rect.left() + CARD_PAD, theme_rect.top() + 36.0),
            Vec2::new(theme_rect.width() - CARD_PAD * 2.0, 36.0),
        );
        let active_idx = match cfg.theme_mode {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::Custom => 2,
        };
        if let Some(picked) = draw_segmented_control(
            ui,
            ctx,
            track_rect,
            &["Dark", "Light", "Custom"],
            active_idx,
            pal,
            app_a,
            "theme_seg",
        ) {
            cfg.theme_mode = match picked {
                0 => ThemeMode::Dark,
                1 => ThemeMode::Light,
                _ => ThemeMode::Custom,
            };
            save_config(cfg);
        }

        if cfg.theme_mode == ThemeMode::Custom {
            let picker_area = Rect::from_min_size(
                Pos2::new(theme_rect.left() + CARD_PAD, track_rect.bottom() + 14.0),
                Vec2::new(theme_rect.width() - CARD_PAD * 2.0, 96.0),
            );
            let mut sub = ui.new_child(egui::UiBuilder::new().max_rect(picker_area));

            sub.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_circle_color_picker(
                    ui,
                    "Background",
                    &mut cfg.custom_bg,
                    pal,
                    app_a,
                    "custom_bg_pick",
                ) {
                    save_config(cfg);
                }
                ui.add_space(16.0);
                if draw_circle_color_picker(
                    ui,
                    "Accent",
                    &mut cfg.custom_accent,
                    pal,
                    app_a,
                    "custom_acc_pick",
                ) {
                    save_config(cfg);
                }
            });

            sub.add_space(12.0);
            sub.label(
                egui::RichText::new("PRESETS")
                    .font(FontId::new(10.0, font_semibold()))
                    .color(with_alpha(pal.text_muted, app_a)),
            );
            sub.add_space(6.0);

            sub.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (name, bg, acc) in THEME_PRESETS.iter() {
                    let selected = cfg.custom_bg == *bg && cfg.custom_accent == *acc;
                    let (sw_rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                    let resp = resp.on_hover_text(*name);
                    let center = sw_rect.center();

                    if selected {
                        ui.painter().circle_stroke(
                            center,
                            12.5,
                            Stroke::new(1.8_f32, with_alpha(pal.accent, app_a)),
                        );
                    } else if resp.hovered() {
                        ui.painter().circle_stroke(
                            center,
                            12.5,
                            Stroke::new(1.2_f32, pal.hairline(app_a)),
                        );
                    }

                    ui.painter().circle_filled(
                        center,
                        9.5,
                        with_alpha(Color32::from_rgb(bg[0], bg[1], bg[2]), app_a),
                    );
                    ui.painter().circle_stroke(
                        center,
                        9.5,
                        Stroke::new(1.0_f32, pal.hairline(app_a)),
                    );
                    ui.painter().circle_filled(
                        center,
                        4.0,
                        with_alpha(Color32::from_rgb(acc[0], acc[1], acc[2]), app_a),
                    );

                    if resp.clicked() {
                        cfg.custom_bg = *bg;
                        cfg.custom_accent = *acc;
                        save_config(cfg);
                    }
                }
            });
        }
    }

    ui.add_space(CARD_GAP);

    // === 1B. COLLAPSED PILL METRICS CARD ===
    let (pm_a, pm_slide) = stag(0.25, 0.67);
    let (pm_rect, _) = ui.allocate_exact_size(Vec2::new(width, 98.0), Sense::hover());

    if pm_a > 0.01 {
        let pm_rect = pm_rect.translate(Vec2::new(0.0, pm_slide));
        draw_tonal_card(ui.painter(), pm_rect, pal, pm_a);

        ui.painter().text(
            Pos2::new(pm_rect.left() + CARD_PAD, pm_rect.top() + 12.0),
            Align2::LEFT_TOP,
            "COLLAPSED PILL",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, pm_a),
        );
        ui.painter().text(
            Pos2::new(pm_rect.right() - CARD_PAD, pm_rect.top() + 12.0),
            Align2::RIGHT_TOP,
            "Min 1 active",
            FontId::new(10.0, FontFamily::Proportional),
            with_alpha(pal.text_muted, pm_a * 0.8),
        );

        let inner_w = pm_rect.width() - CARD_PAD * 2.0;
        let gap = 6.0;
        let chip_h = 24.0;
        let r1_w = (inner_w - gap * 3.0) / 4.0;
        let r1_y = pm_rect.top() + 34.0;
        let r2_y = pm_rect.top() + 64.0;

        let mut metrics_changed = false;
        let row1: [(&str, &str, bool); 4] = [
            ("CPU %", "pm_cpu", cfg.pill_metrics.cpu_percent),
            ("Temp °C", "pm_tmp", cfg.pill_metrics.temp_c),
            ("GHz", "pm_ghz", cfg.pill_metrics.cpu_ghz),
            ("RAM", "pm_ram", cfg.pill_metrics.ram),
        ];
        for (i, (label, id, on)) in row1.into_iter().enumerate() {
            let cr = Rect::from_min_size(
                Pos2::new(pm_rect.left() + CARD_PAD + (i as f32) * (r1_w + gap), r1_y),
                Vec2::new(r1_w, chip_h),
            );
            let locked = on && !cfg.pill_metrics.can_toggle_off(on);
            if draw_metric_toggle_chip(ui, cr, label, on, locked, pal, pm_a, id) && !locked {
                match i {
                    0 => cfg.pill_metrics.cpu_percent = !on,
                    1 => cfg.pill_metrics.temp_c = !on,
                    2 => cfg.pill_metrics.cpu_ghz = !on,
                    _ => cfg.pill_metrics.ram = !on,
                }
                metrics_changed = true;
            }
        }

        let r2_w = (inner_w - gap * 2.0) / 3.0;
        let bat_label = if has_battery {
            "Battery"
        } else {
            "Battery (—)"
        };
        let row2: [(&str, &str, bool); 3] = [
            ("GPU %", "pm_gpu", cfg.pill_metrics.gpu_percent),
            ("Net", "pm_net", cfg.pill_metrics.net),
            (bat_label, "pm_bat", cfg.pill_metrics.battery),
        ];
        for (i, (label, id, on)) in row2.into_iter().enumerate() {
            let cr = Rect::from_min_size(
                Pos2::new(pm_rect.left() + CARD_PAD + (i as f32) * (r2_w + gap), r2_y),
                Vec2::new(r2_w, chip_h),
            );
            let locked = on && !cfg.pill_metrics.can_toggle_off(on);
            let dim = if i == 2 && !has_battery && !on {
                0.65
            } else {
                1.0
            };
            if draw_metric_toggle_chip(ui, cr, label, on, locked, pal, pm_a * dim, id) && !locked {
                match i {
                    0 => cfg.pill_metrics.gpu_percent = !on,
                    1 => cfg.pill_metrics.net = !on,
                    _ => cfg.pill_metrics.battery = !on,
                }
                metrics_changed = true;
            }
        }

        if metrics_changed {
            cfg.pill_metrics.ensure_at_least_one();
            save_config(cfg);
            action.metrics_changed = true;
        }
    }

    ui.add_space(CARD_GAP);

    // === 2. PHYSICS CARD ===
    let (mot_a, mot_slide) = stag(0.28, 0.70);
    let (mot_rect, _) = ui.allocate_exact_size(Vec2::new(width, 72.0), Sense::hover());

    if mot_a > 0.01 {
        let mot_rect = mot_rect.translate(Vec2::new(0.0, mot_slide));
        draw_tonal_card(ui.painter(), mot_rect, pal, mot_a);

        ui.painter().text(
            Pos2::new(mot_rect.left() + CARD_PAD, mot_rect.top() + 12.0),
            Align2::LEFT_TOP,
            "PHYSICS",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, mot_a),
        );

        let phys_row = Rect::from_min_size(
            Pos2::new(mot_rect.left() + CARD_PAD, mot_rect.top() + 34.0),
            Vec2::new(mot_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        if draw_animated_toggle_row(
            ui,
            ctx,
            phys_row,
            "Click & drag physics",
            cfg.physics_enabled,
            pal,
            mot_a,
            "toggle_physics",
        ) {
            cfg.physics_enabled = !cfg.physics_enabled;
            save_config(cfg);
        }
    }

    ui.add_space(CARD_GAP);

    // === 2B. POSITION & DRAG GUIDES CARD ===
    let (gd_a, gd_slide) = stag(0.32, 0.74);
    let (gd_rect, _) = ui.allocate_exact_size(Vec2::new(width, 176.0), Sense::hover());

    if gd_a > 0.01 {
        let gd_rect = gd_rect.translate(Vec2::new(0.0, gd_slide));
        draw_tonal_card(ui.painter(), gd_rect, pal, gd_a);

        ui.painter().text(
            Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 12.0),
            Align2::LEFT_TOP,
            "POSITION & GUIDES",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, gd_a),
        );

        // Monitor selector row
        let mon_row = Rect::from_min_size(
            Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 34.0),
            Vec2::new(gd_rect.width() - CARD_PAD * 2.0, 28.0),
        );
        ui.painter().text(
            Pos2::new(mon_row.left(), mon_row.center().y),
            Align2::LEFT_CENTER,
            "Display",
            FontId::new(12.0, FontFamily::Proportional),
            with_alpha(pal.text_secondary, gd_a),
        );
        let mon_count = monitors.len();
        let active_mon_idx = monitors
            .iter()
            .position(|m| m.id == active_monitor_id)
            .unwrap_or(0);
        if mon_count <= 1 {
            let badge = Rect::from_min_size(
                Pos2::new(mon_row.right() - 72.0, mon_row.center().y - 11.0),
                Vec2::new(72.0, 22.0),
            );
            ui.painter().rect_filled(
                badge,
                CornerRadius::same(7),
                with_alpha(pal.bg_raised, gd_a),
            );
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                "Primary",
                FontId::new(10.5, font_semibold()),
                with_alpha(pal.text_muted, gd_a),
            );
        } else if mon_count <= 4 {
            let labels_owned: Vec<String> =
                monitors.iter().map(|m| m.short_label.clone()).collect();
            let labels_ref: Vec<&str> = labels_owned.iter().map(String::as_str).collect();
            let seg_w = (mon_count as f32 * 40.0 + 12.0).min(176.0);
            let seg_rect = Rect::from_min_size(
                Pos2::new(mon_row.right() - seg_w, mon_row.top() + 1.0),
                Vec2::new(seg_w, 26.0),
            );
            if let Some(picked) = draw_segmented_control(
                ui,
                ctx,
                seg_rect,
                &labels_ref,
                active_mon_idx,
                pal,
                gd_a,
                "mon_seg",
            ) {
                if let Some(m) = monitors.get(picked) {
                    action.move_to_monitor = Some((m.id.clone(), m.is_primary));
                }
            }
        } else {
            let step_w = 112.0;
            let step_rect = Rect::from_min_size(
                Pos2::new(mon_row.right() - step_w, mon_row.top() + 1.0),
                Vec2::new(step_w, 26.0),
            );
            let prev_r = Rect::from_min_size(step_rect.min, Vec2::new(28.0, 26.0));
            let next_r = Rect::from_min_size(
                Pos2::new(step_rect.right() - 28.0, step_rect.top()),
                Vec2::new(28.0, 26.0),
            );
            ui.painter().rect_filled(
                step_rect,
                CornerRadius::same(8),
                with_alpha(pal.bg_raised, gd_a),
            );
            let pr = ui.interact(prev_r, ui.id().with("mon_prev"), Sense::click());
            let nr = ui.interact(next_r, ui.id().with("mon_next"), Sense::click());
            ui.painter().text(
                prev_r.center(),
                Align2::CENTER_CENTER,
                "<",
                FontId::new(11.5, font_semibold()),
                with_alpha(pal.text_secondary, gd_a),
            );
            ui.painter().text(
                step_rect.center(),
                Align2::CENTER_CENTER,
                format!("{} / {}", active_mon_idx + 1, mon_count),
                FontId::new(11.0, FontFamily::Monospace),
                with_alpha(pal.text_primary, gd_a),
            );
            ui.painter().text(
                next_r.center(),
                Align2::CENTER_CENTER,
                ">",
                FontId::new(11.5, font_semibold()),
                with_alpha(pal.text_secondary, gd_a),
            );
            if pr.clicked() {
                let ni = (active_mon_idx + mon_count - 1) % mon_count;
                if let Some(m) = monitors.get(ni) {
                    action.move_to_monitor = Some((m.id.clone(), m.is_primary));
                }
            } else if nr.clicked() {
                let ni = (active_mon_idx + 1) % mon_count;
                if let Some(m) = monitors.get(ni) {
                    action.move_to_monitor = Some((m.id.clone(), m.is_primary));
                }
            }
        }

        let show_row = Rect::from_min_size(
            Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 68.0),
            Vec2::new(gd_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        if draw_animated_toggle_row(
            ui,
            ctx,
            show_row,
            "Show drag guides",
            cfg.show_drag_guides,
            pal,
            gd_a,
            "toggle_drag_guides",
        ) {
            cfg.show_drag_guides = !cfg.show_drag_guides;
            save_config(cfg);
        }

        let int_track = Rect::from_min_size(
            Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 100.0),
            Vec2::new(gd_rect.width() - CARD_PAD * 2.0, 28.0),
        );
        let int_idx = match cfg.guide_intensity {
            GuideIntensity::Subtle => 0,
            GuideIntensity::Normal => 1,
        };
        if let Some(picked) = draw_segmented_control(
            ui,
            ctx,
            int_track,
            &["Subtle", "Normal"],
            int_idx,
            pal,
            gd_a * if cfg.show_drag_guides { 1.0 } else { 0.45 },
            "guide_int_seg",
        ) {
            cfg.guide_intensity = match picked {
                0 => GuideIntensity::Subtle,
                _ => GuideIntensity::Normal,
            };
            save_config(cfg);
        }

        let reset_rect = Rect::from_min_size(
            Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 136.0),
            Vec2::new(gd_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        let reset_resp = ui
            .interact(reset_rect, ui.id().with("reset_pos_btn"), Sense::click())
            .on_hover_text("Reset to primary monitor Top-center");
        let btn_bg = if reset_resp.is_pointer_button_down_on() {
            pal.pressed_fill(gd_a)
        } else if reset_resp.hovered() {
            with_alpha(pal.accent, gd_a * 0.16)
        } else {
            with_alpha(pal.bg_raised, gd_a)
        };
        ui.painter()
            .rect_filled(reset_rect, CornerRadius::same(9), btn_bg);
        ui.painter().text(
            reset_rect.center(),
            Align2::CENTER_CENTER,
            "Reset position (Top · center)",
            FontId::new(11.5, font_semibold()),
            with_alpha(
                if reset_resp.hovered() {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                gd_a,
            ),
        );
        if reset_resp.clicked() {
            action.reset_position = true;
        }
    }

    ui.add_space(CARD_GAP);

    // === 3. SYSTEM CARD ===
    let (sys_a, sys_slide) = stag(0.35, 0.78);
    let (sys_rect, _) = ui.allocate_exact_size(Vec2::new(width, 136.0), Sense::hover());

    if sys_a > 0.01 {
        let sys_rect = sys_rect.translate(Vec2::new(0.0, sys_slide));
        draw_tonal_card(ui.painter(), sys_rect, pal, sys_a);

        ui.painter().text(
            Pos2::new(sys_rect.left() + CARD_PAD, sys_rect.top() + 12.0),
            Align2::LEFT_TOP,
            "SYSTEM",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, sys_a),
        );

        let row1 = Rect::from_min_size(
            Pos2::new(sys_rect.left() + CARD_PAD, sys_rect.top() + 36.0),
            Vec2::new(sys_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        #[cfg(target_os = "windows")]
        let startup_label = "Run on Windows startup";
        #[cfg(not(target_os = "windows"))]
        let startup_label = "Run on login";

        if draw_animated_toggle_row(
            ui,
            ctx,
            row1,
            startup_label,
            *startup_enabled,
            pal,
            sys_a,
            "toggle_startup",
        ) {
            let next = !*startup_enabled;
            if set_startup_enabled(next) {
                *startup_enabled = next;
            }
        }

        let row2 = Rect::from_min_size(
            Pos2::new(sys_rect.left() + CARD_PAD, sys_rect.top() + 68.0),
            Vec2::new(sys_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        if draw_animated_toggle_row(
            ui,
            ctx,
            row2,
            "Add Desktop icon",
            *desktop_icon_enabled,
            pal,
            sys_a,
            "toggle_desktop",
        ) {
            let next = !*desktop_icon_enabled;
            if set_desktop_shortcut(next) {
                *desktop_icon_enabled = next;
            }
        }

        let row3 = Rect::from_min_size(
            Pos2::new(sys_rect.left() + CARD_PAD, sys_rect.top() + 100.0),
            Vec2::new(sys_rect.width() - CARD_PAD * 2.0, 26.0),
        );
        if draw_animated_toggle_row(
            ui,
            ctx,
            row3,
            "Auto-hide on fullscreen",
            cfg.auto_hide_fullscreen,
            pal,
            sys_a,
            "toggle_autohide_fs",
        ) {
            cfg.auto_hide_fullscreen = !cfg.auto_hide_fullscreen;
            save_config(cfg);
            action.auto_hide_changed = true;
        }
    }

    ui.add_space(12.0);

    // === 4. FOOTER ===
    let (foot_a, foot_slide) = stag(0.42, 0.85);
    let (about_rect, _) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::hover());
    if foot_a > 0.01 {
        let about_rect = about_rect.translate(Vec2::new(0.0, foot_slide));
        ui.painter().text(
            Pos2::new(about_rect.left() + 4.0, about_rect.top() + 2.0),
            Align2::LEFT_TOP,
            concat!(
                "NOTCHelemetry v",
                env!("CARGO_PKG_VERSION"),
                " · Made by MarlGian"
            ),
            FontId::new(10.5, FontFamily::Proportional),
            with_alpha(pal.text_muted, foot_a),
        );
        ui.painter().text(
            Pos2::new(about_rect.left() + 4.0, about_rect.top() + 16.0),
            Align2::LEFT_TOP,
            "Click notch to open/close · Drag anywhere to magnetic-dock",
            FontId::new(10.0, FontFamily::Proportional),
            with_alpha(pal.text_muted, foot_a * 0.78),
        );
    }

    action
}
