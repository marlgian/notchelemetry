use crate::config::{DockEdge, Palette};
use crate::icons;
use crate::telemetry::TelemetrySnapshot;
use crate::ui::chart::{draw_cpu_chart, ChartCache};
use crate::ui::components::{
    draw_circle_icon_btn, draw_gradient_bar_row, draw_metric_chip, draw_ring_gauge, draw_tonal_card,
};
use crate::ui::launcher::{render_quick_launch, QuickLaunchState};
use crate::ui::metrics::{
    disk_color, format_rate, format_uptime, format_vram_mb, ram_color, temp_status,
};
use crate::ui::themes::{font_mono_bold, font_semibold};
use crate::ui::{smoothstep, with_alpha, CARD_GAP, CARD_PAD, DRAG_START_THRESHOLD};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Vec2,
};
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct HeaderAction {
    pub(crate) header_clicked: Option<Pos2>,
    pub(crate) start_drag_collapse: bool,
    pub(crate) toggle_settings: bool,
    pub(crate) toggle_pin: bool,
    pub(crate) collapse_clicked: Option<Pos2>,
    pub(crate) quit_clicked: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_header(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    width: f32,
    dock_edge: DockEdge,
    show_settings: bool,
    pinned_open: bool,
    drag_pending_after_collapse: bool,
    dot_color: Color32,
    pal: &Palette,
    open_t: f32,
    win_off: Vec2,
) -> HeaderAction {
    let mut action = HeaderAction::default();
    let slide_vec = |amount: f32| match dock_edge {
        DockEdge::Top => Vec2::new(0.0, amount),
        DockEdge::Bottom => Vec2::new(0.0, -amount),
        DockEdge::Left => Vec2::new(amount, 0.0),
        DockEdge::Right => Vec2::new(-amount, 0.0),
    };

    let hdr_a = smoothstep(0.15, 0.55, open_t);
    let hdr_slide = slide_vec((1.0 - hdr_a) * 6.0);
    if hdr_a <= 0.01 {
        return action;
    }

    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
    let header_rect = header_rect.translate(hdr_slide);

    let btn_sz = 28.0;
    let btn_gap = 2.0;
    let close_rect = Rect::from_min_size(
        Pos2::new(
            header_rect.right() - btn_sz,
            header_rect.center().y - btn_sz * 0.5,
        ),
        Vec2::splat(btn_sz),
    );
    let collapse_rect = Rect::from_min_size(
        Pos2::new(close_rect.left() - btn_gap - btn_sz, close_rect.top()),
        Vec2::splat(btn_sz),
    );
    let pin_rect = Rect::from_min_size(
        Pos2::new(collapse_rect.left() - btn_gap - btn_sz, close_rect.top()),
        Vec2::splat(btn_sz),
    );
    let set_rect = Rect::from_min_size(
        Pos2::new(pin_rect.left() - btn_gap - btn_sz, close_rect.top()),
        Vec2::splat(btn_sz),
    );

    // Header bar: click = smooth spring close; drag (>6px) = collapse first, then free drag!
    let drag_zone = Rect::from_min_max(
        header_rect.min,
        Pos2::new(set_rect.left() - 6.0, header_rect.bottom()),
    );
    let hdr_resp = ui
        .interact(
            drag_zone,
            egui::Id::new("header_dock_drag"),
            Sense::click_and_drag(),
        )
        .on_hover_text("Click to collapse · Hold & drag anywhere to dock");

    if hdr_resp.clicked() {
        let c = hdr_resp
            .interact_pointer_pos()
            .unwrap_or_else(|| header_rect.center())
            + win_off;
        action.header_clicked = Some(c);
    } else if hdr_resp.dragged() && !drag_pending_after_collapse {
        if let (Some(origin), Some(cur)) = (
            ctx.input(|i| i.pointer.press_origin()),
            hdr_resp.interact_pointer_pos(),
        ) {
            if (cur - origin).length() >= DRAG_START_THRESHOLD {
                action.start_drag_collapse = true;
            }
        }
    }

    // Status dot with subtle soft glow
    let dot_center = Pos2::new(header_rect.left() + 6.0, header_rect.center().y);
    ui.painter()
        .circle_filled(dot_center, 7.0, with_alpha(dot_color, hdr_a * 0.18));
    ui.painter()
        .circle_filled(dot_center, 3.5, with_alpha(dot_color, hdr_a));

    ui.painter().text(
        Pos2::new(header_rect.left() + 20.0, header_rect.center().y),
        Align2::LEFT_CENTER,
        if show_settings {
            "Settings"
        } else {
            "NOTCHelemetry"
        },
        FontId::new(13.0, font_semibold()),
        with_alpha(pal.text_primary, hdr_a),
    );

    // 1. Settings / Back button
    if draw_circle_icon_btn(
        ui,
        set_rect,
        show_settings,
        pal,
        hdr_a,
        "set_btn",
        if show_settings { "Back" } else { "Settings" },
        |p, c, col| {
            if show_settings {
                icons::draw_back_arrow(p, c, 12.0, col);
            } else {
                icons::draw_cog(p, c, 5.8, col);
            }
        },
    ) {
        action.toggle_settings = true;
    }

    // 2. Push-Pin button
    if draw_circle_icon_btn(
        ui,
        pin_rect,
        pinned_open,
        pal,
        hdr_a,
        "pin_btn",
        if pinned_open { "Unpin" } else { "Keep open" },
        |p, c, col| icons::draw_pushpin(p, c, 12.0, col, pinned_open),
    ) {
        action.toggle_pin = true;
    }

    // 3. Collapse chevron (always routes through request_close)
    if draw_circle_icon_btn(
        ui,
        collapse_rect,
        false,
        pal,
        hdr_a,
        "collapse_btn",
        "Collapse notch",
        |p, c, col| icons::draw_collapse_chevron(p, c, 12.0, dock_edge, col),
    ) {
        action.collapse_clicked = Some(collapse_rect.center() + win_off);
    }

    // 4. Close X (routes through request_close then exits)
    if draw_circle_icon_btn(
        ui,
        close_rect,
        false,
        pal,
        hdr_a,
        "close_btn",
        "Quit NOTCHelemetry",
        |p, c, col| icons::draw_close(p, c, 11.5, col),
    ) {
        action.quit_clicked = true;
    }

    action
}

/// Renders the expanded telemetry dashboard. Returns `true` if shortcuts were modified.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_telemetry(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    width: f32,
    snap: &TelemetrySnapshot,
    cpu_history: &VecDeque<f32>,
    telem_version: u64,
    chart_cache: &mut ChartCache,
    launcher: &mut QuickLaunchState<'_>,
    pal: &Palette,
    anim_t: f32,
) -> bool {
    let stag = |start: f32, end: f32| -> (f32, f32) {
        let a = smoothstep(start, end, anim_t);
        (a, (1.0 - a) * 6.0)
    };

    // Direct 1 Hz telemetry values (no per-second internal animate_value_with_time repaint storms,
    // keeping open_static strictly at 1 FPS and <1.0% CPU!)
    let anim_cpu = snap.cpu_percent;
    let anim_ghz = snap.cpu_mhz;
    let anim_temp = snap.temp_c;
    let anim_ram_frac = (snap.ram_percent / 100.0).clamp(0.0, 1.0);
    let anim_disk_frac = (snap.disk_used_percent / 100.0).clamp(0.0, 1.0);

    // === 1. HERO METRICS ===
    let (hero_a, hero_slide) = stag(0.22, 0.62);
    let card_w = (width - CARD_GAP) * 0.5;
    let card_h = 94.0;
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(width, card_h), Sense::hover());

    if hero_a > 0.01 {
        let row_rect = row_rect.translate(Vec2::new(0.0, hero_slide));
        let cpu_card = Rect::from_min_size(row_rect.min, Vec2::new(card_w, card_h));
        let temp_card = Rect::from_min_size(
            Pos2::new(row_rect.min.x + card_w + CARD_GAP, row_rect.min.y),
            Vec2::new(card_w, card_h),
        );

        draw_tonal_card(ui.painter(), cpu_card, pal, hero_a);
        ui.painter().text(
            Pos2::new(cpu_card.left() + CARD_PAD, cpu_card.top() + 12.0),
            Align2::LEFT_TOP,
            "CPU",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, hero_a),
        );
        ui.painter().text(
            Pos2::new(cpu_card.left() + CARD_PAD, cpu_card.top() + 30.0),
            Align2::LEFT_TOP,
            format!("{:.0}%", anim_cpu),
            FontId::new(28.0, font_mono_bold()),
            with_alpha(pal.text_primary, hero_a),
        );
        let freq_label = if anim_ghz >= 1000.0 {
            format!("{:.2} GHz", anim_ghz / 1000.0)
        } else if anim_ghz > 0.0 {
            format!("{:.0} MHz", anim_ghz)
        } else {
            "—".to_owned()
        };
        ui.painter().text(
            Pos2::new(cpu_card.left() + CARD_PAD, cpu_card.bottom() - 12.0),
            Align2::LEFT_BOTTOM,
            freq_label,
            FontId::new(11.5, FontFamily::Monospace),
            with_alpha(pal.text_muted, hero_a),
        );

        let gauge_center = Pos2::new(cpu_card.right() - 28.0, cpu_card.center().y + 4.0);
        draw_ring_gauge(
            ui.painter(),
            gauge_center,
            16.0,
            3.2,
            (anim_cpu / 100.0).clamp(0.0, 1.0),
            pal.accent,
            pal.bg_raised,
            hero_a,
        );

        draw_tonal_card(ui.painter(), temp_card, pal, hero_a);
        let (temp_label, temp_col) = temp_status(snap.temp_c, pal);
        ui.painter().text(
            Pos2::new(temp_card.left() + CARD_PAD, temp_card.top() + 12.0),
            Align2::LEFT_TOP,
            "TEMPERATURE",
            FontId::new(10.5, font_semibold()),
            with_alpha(pal.text_muted, hero_a),
        );
        let temp_str = match anim_temp {
            Some(t) => format!("{:.0}°C", t),
            None => "—".to_owned(),
        };
        ui.painter().text(
            Pos2::new(temp_card.left() + CARD_PAD, temp_card.top() + 30.0),
            Align2::LEFT_TOP,
            temp_str,
            FontId::new(28.0, font_mono_bold()),
            with_alpha(
                if snap.temp_c.map(|t| t >= 72.0).unwrap_or(false) {
                    temp_col
                } else {
                    pal.text_primary
                },
                hero_a,
            ),
        );

        let chip_galley = ui.painter().layout_no_wrap(
            temp_label.to_owned(),
            FontId::new(10.5, font_semibold()),
            with_alpha(temp_col, hero_a),
        );
        let chip_w = chip_galley.size().x + 14.0;
        let chip_h = 18.0;
        let chip_rect = Rect::from_min_size(
            Pos2::new(
                temp_card.left() + CARD_PAD,
                temp_card.bottom() - 11.0 - chip_h,
            ),
            Vec2::new(chip_w, chip_h),
        );
        ui.painter().rect_filled(
            chip_rect,
            CornerRadius::same(9),
            with_alpha(temp_col, hero_a * 0.16),
        );
        ui.painter().galley(
            Pos2::new(
                chip_rect.left() + 7.0,
                chip_rect.center().y - chip_galley.size().y * 0.5,
            ),
            chip_galley,
            Color32::TRANSPARENT,
        );
    }

    ui.add_space(CARD_GAP);

    // === 2. CPU LOAD CHART ===
    let (chart_a, chart_slide) = stag(0.29, 0.69);
    let chart_h = 114.0;
    let (chart_rect, chart_resp) =
        ui.allocate_exact_size(Vec2::new(width, chart_h), Sense::hover());
    if chart_a > 0.01 {
        let chart_rect = chart_rect.translate(Vec2::new(0.0, chart_slide));
        draw_cpu_chart(
            ui.painter(),
            chart_cache,
            telem_version,
            chart_rect,
            cpu_history,
            chart_resp.hover_pos(),
            pal,
            chart_a,
        );
    }

    ui.add_space(CARD_GAP);

    // === 3. GPU / MEMORY / STORAGE / BATTERY / NETWORK & UPTIME ===
    let (bars_a, bars_slide) = stag(0.36, 0.76);
    let has_gpu =
        snap.gpu_percent.is_some() || snap.gpu_vram_used_mb.is_some() || snap.gpu_temp_c.is_some();
    let bars_h =
        130.0 + if has_gpu { 34.0 } else { 0.0 } + if snap.battery.is_some() { 34.0 } else { 0.0 };
    let (list_rect, _) = ui.allocate_exact_size(Vec2::new(width, bars_h), Sense::hover());

    if bars_a > 0.01 {
        let list_rect = list_rect.translate(Vec2::new(0.0, bars_slide));
        draw_tonal_card(ui.painter(), list_rect, pal, bars_a);

        let row_w = list_rect.width() - CARD_PAD * 2.0;
        let mut y = list_rect.top() + CARD_PAD;

        if has_gpu {
            let gpu_pct = snap.gpu_percent.unwrap_or(0.0);
            let gpu_frac = (gpu_pct / 100.0).clamp(0.0, 1.0);
            let gpu_color = if gpu_pct >= 90.0 {
                pal.semantic_crit
            } else if gpu_pct >= 75.0 {
                pal.semantic_warn
            } else {
                pal.accent
            };
            let mut parts: Vec<String> = Vec::new();
            match snap.gpu_percent {
                Some(g) => parts.push(format!("{:.0}%", g)),
                None => parts.push("—".to_owned()),
            }
            if let Some(ded) = snap.gpu_vram_used_mb {
                parts.push(format_vram_mb(ded));
            } else if let Some(sh) = snap.gpu_vram_shared_mb {
                parts.push(format!("{} shared", format_vram_mb(sh)));
            }
            if let Some(gt) = snap.gpu_temp_c {
                parts.push(format!("{:.0}°C", gt));
            }
            draw_gradient_bar_row(
                ui.painter(),
                Pos2::new(list_rect.left() + CARD_PAD, y),
                row_w,
                "GPU",
                &parts.join(" · "),
                gpu_frac,
                gpu_color,
                pal,
                bars_a,
            );
            y += 34.0;
        }

        draw_gradient_bar_row(
            ui.painter(),
            Pos2::new(list_rect.left() + CARD_PAD, y),
            row_w,
            "MEMORY",
            &format!("{:.1} / {:.1} GB", snap.ram_used_gb, snap.ram_total_gb),
            anim_ram_frac,
            ram_color(snap.ram_percent, pal),
            pal,
            bars_a,
        );
        y += 34.0;

        #[cfg(target_os = "windows")]
        let storage_label = "STORAGE C:";
        #[cfg(not(target_os = "windows"))]
        let storage_label = "STORAGE /";

        draw_gradient_bar_row(
            ui.painter(),
            Pos2::new(list_rect.left() + CARD_PAD, y),
            row_w,
            storage_label,
            &format!("{:.1} GB free", snap.disk_free_gb),
            anim_disk_frac,
            disk_color(snap.disk_used_percent, pal),
            pal,
            bars_a,
        );
        y += 34.0;

        if let Some(ref bat) = snap.battery {
            let anim_bat_frac = (bat.percent as f32 / 100.0).clamp(0.0, 1.0);
            let bat_color = if bat.percent <= 15 && !bat.charging {
                pal.semantic_crit
            } else if bat.charging {
                pal.semantic_ok
            } else {
                pal.accent
            };
            let state = if bat.charging {
                "Charging"
            } else {
                "On battery"
            };
            draw_gradient_bar_row(
                ui.painter(),
                Pos2::new(list_rect.left() + CARD_PAD, y),
                row_w,
                "BATTERY",
                &format!("{}% · {}", bat.percent, state),
                anim_bat_frac,
                bat_color,
                pal,
                bars_a,
            );
            y += 34.0;
        }

        y += 4.0;
        let chip_gap = 6.0;
        let chip_w = (row_w - chip_gap * 2.0) / 3.0;
        let chip_h = 26.0;

        let down_rect = Rect::from_min_size(
            Pos2::new(list_rect.left() + CARD_PAD, y),
            Vec2::new(chip_w, chip_h),
        );
        let up_rect = Rect::from_min_size(
            Pos2::new(down_rect.right() + chip_gap, y),
            Vec2::new(chip_w, chip_h),
        );
        let uptime_rect = Rect::from_min_size(
            Pos2::new(up_rect.right() + chip_gap, y),
            Vec2::new(chip_w, chip_h),
        );

        draw_metric_chip(
            ui.painter(),
            down_rect,
            &format_rate(snap.net_rx_bps),
            pal.semantic_ok,
            pal,
            bars_a,
            |p, c, col| icons::draw_arrow_down(p, c, 9.0, col),
        );
        draw_metric_chip(
            ui.painter(),
            up_rect,
            &format_rate(snap.net_tx_bps),
            pal.accent,
            pal,
            bars_a,
            |p, c, col| icons::draw_arrow_up(p, c, 9.0, col),
        );
        draw_metric_chip(
            ui.painter(),
            uptime_rect,
            &format_uptime(snap.uptime_secs),
            pal.text_muted,
            pal,
            bars_a,
            |p, c, col| icons::draw_clock(p, c, 9.5, col),
        );
    }

    ui.add_space(CARD_GAP);

    // === 4. QUICK LAUNCH ===
    let (ql_a, ql_slide) = stag(0.43, 0.83);
    render_quick_launch(ui, ctx, width, launcher, pal, ql_a, ql_slide)
}
