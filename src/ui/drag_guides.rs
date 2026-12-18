use crate::config::{DockEdge, GuideIntensity, Palette};
use crate::physics::{MagneticSnap, SNAP_RADIUS};
use crate::ui::components::draw_dashed_rounded_rect;
use crate::ui::themes::font_semibold;
use crate::ui::with_alpha;
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
};
use std::f32::consts::TAU;

/// Contrasting outline color for guide lines so dashed lines remain visible on both light & dark wallpapers.
fn guide_contrast_color(accent: Color32, alpha: f32) -> Color32 {
    let luma = 0.299 * accent.r() as f32 + 0.587 * accent.g() as f32 + 0.114 * accent.b() as f32;
    let a = (255.0 * alpha.clamp(0.0, 1.0)).round() as u8;
    if luma > 130.0 {
        Color32::from_rgba_unmultiplied(10, 12, 16, a)
    } else {
        Color32::from_rgba_unmultiplied(248, 250, 252, a)
    }
}

fn draw_contrasting_dashed_segment(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    dash: f32,
    gap: f32,
    main_stroke: Stroke,
    underlay_stroke: Stroke,
) {
    let seg_len = a.distance(b);
    if seg_len < 0.5 {
        return;
    }
    let dir = (b - a) / seg_len;
    let period = dash + gap;
    let mut s = 0.0_f32;
    while s < seg_len {
        let end = (s + dash).min(seg_len);
        let p0 = a + dir * s;
        let p1 = a + dir * end;
        painter.line_segment([p0, p1], underlay_stroke);
        painter.line_segment([p0, p1], main_stroke);
        s += period;
    }
}

/// Draw the complete "Never Get Lost" drag alignment overlay:
/// 1) Center dashed crosshair (6px/6px + contrasting underlay) + 10px center ring/dot + 25%/75% edge ticks
/// 2) Non-overlapping Voronoi edge snap zone bands (SNAP_RADIUS) with winning-edge highlight & label chip
/// 3) Translucent sliding ghost outline at snapped slot + "CENTER" detent chip
/// 4) Live tabular-monospace position readout chip following 16px below-right of the blob (flipping near borders)
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_drag_guides(
    painter: &egui::Painter,
    work: Rect,
    blob_rect: Rect,
    active_snap: Option<MagneticSnap>,
    ghost_local: Option<Rect>,
    readout: &str,
    fade_alpha: f32,
    intensity: GuideIntensity,
    allow_motion: bool,
    elapsed_secs: f32,
    pal: &Palette,
) {
    let int_mul = match intensity {
        GuideIntensity::Subtle => 0.60,
        GuideIntensity::Normal => 1.00,
    };
    let a = (fade_alpha * int_mul).clamp(0.0, 1.0);
    if a <= 0.004 {
        return;
    }

    let r = SNAP_RADIUS
        .min(work.width() * 0.45)
        .min(work.height() * 0.45);
    let winning_edge = active_snap.map(|ms| ms.edge);
    let pulse = if allow_motion {
        // Gentle <= 1.2 Hz pulse (0.95 Hz, tiny 12% amplitude, zero strobing)
        0.90 + 0.10 * (elapsed_secs * TAU * 0.95).sin()
    } else {
        1.0
    };

    // === 2. EDGE SNAP ZONES (4 non-overlapping corner-clipped trapezoids -> winning edge owns corners!) ===
    type ZoneDef<'a> = (DockEdge, &'a str, [Pos2; 4], [Pos2; 2], Pos2);
    let zones: [ZoneDef<'_>; 4] = [
        (
            DockEdge::Top,
            "TOP",
            [
                Pos2::new(work.left(), work.top()),
                Pos2::new(work.right(), work.top()),
                Pos2::new(work.right() - r, work.top() + r),
                Pos2::new(work.left() + r, work.top() + r),
            ],
            [
                Pos2::new(work.left() + r, work.top() + r),
                Pos2::new(work.right() - r, work.top() + r),
            ],
            Pos2::new(work.center().x, work.top() + 20.0),
        ),
        (
            DockEdge::Bottom,
            "BOTTOM",
            [
                Pos2::new(work.left() + r, work.bottom() - r),
                Pos2::new(work.right() - r, work.bottom() - r),
                Pos2::new(work.right(), work.bottom()),
                Pos2::new(work.left(), work.bottom()),
            ],
            [
                Pos2::new(work.left() + r, work.bottom() - r),
                Pos2::new(work.right() - r, work.bottom() - r),
            ],
            Pos2::new(work.center().x, work.bottom() - 20.0),
        ),
        (
            DockEdge::Left,
            "LEFT",
            [
                Pos2::new(work.left(), work.top()),
                Pos2::new(work.left() + r, work.top() + r),
                Pos2::new(work.left() + r, work.bottom() - r),
                Pos2::new(work.left(), work.bottom()),
            ],
            [
                Pos2::new(work.left() + r, work.top() + r),
                Pos2::new(work.left() + r, work.bottom() - r),
            ],
            Pos2::new(work.left() + 34.0, work.center().y),
        ),
        (
            DockEdge::Right,
            "RIGHT",
            [
                Pos2::new(work.right() - r, work.top() + r),
                Pos2::new(work.right(), work.top()),
                Pos2::new(work.right(), work.bottom()),
                Pos2::new(work.right() - r, work.bottom() - r),
            ],
            [
                Pos2::new(work.right() - r, work.top() + r),
                Pos2::new(work.right() - r, work.bottom() - r),
            ],
            Pos2::new(work.right() - 34.0, work.center().y),
        ),
    ];

    for (edge, label, quad, inner_seg, chip_center) in zones {
        let is_active = winning_edge == Some(edge);
        let band_alpha = if is_active {
            0.20 * a * pulse
        } else {
            0.06 * a
        };
        let border_alpha = if is_active {
            0.45 * a * pulse
        } else {
            0.18 * a
        };

        painter.add(Shape::convex_polygon(
            quad.to_vec(),
            with_alpha(pal.accent, band_alpha),
            Stroke::NONE,
        ));
        painter.line_segment(
            inner_seg,
            Stroke::new(
                1.0_f32,
                guide_contrast_color(pal.accent, border_alpha * 0.55),
            ),
        );
        painter.line_segment(
            inner_seg,
            Stroke::new(1.0_f32, with_alpha(pal.accent, border_alpha)),
        );

        if is_active {
            let g = painter.layout_no_wrap(
                label.to_owned(),
                FontId::new(10.0, font_semibold()),
                with_alpha(pal.text_primary, fade_alpha),
            );
            let cw = g.size().x + 14.0;
            let ch = 20.0;
            let cr = Rect::from_center_size(chip_center, Vec2::new(cw, ch));
            painter.rect(
                cr,
                CornerRadius::same(10),
                with_alpha(pal.bg_window, fade_alpha * 0.90),
                Stroke::new(1.0_f32, with_alpha(pal.accent, fade_alpha * 0.70)),
                StrokeKind::Inside,
            );
            painter.galley(
                Pos2::new(cr.left() + 7.0, cr.center().y - g.size().y * 0.5),
                g,
                Color32::TRANSPARENT,
            );
        }
    }

    // === 1. CENTER GUIDES (1px dashed crosshair 6px on/6px off, 10px center ring+dot, 25%/75% edge ticks) ===
    let cx = work.center().x;
    let cy = work.center().y;
    let cross_stroke = Stroke::new(1.0_f32, with_alpha(pal.accent, 0.28 * a));
    let cross_under = Stroke::new(2.0_f32, guide_contrast_color(pal.accent, 0.18 * a));
    draw_contrasting_dashed_segment(
        painter,
        Pos2::new(cx, work.top()),
        Pos2::new(cx, work.bottom()),
        6.0,
        6.0,
        cross_stroke,
        cross_under,
    );
    draw_contrasting_dashed_segment(
        painter,
        Pos2::new(work.left(), cy),
        Pos2::new(work.right(), cy),
        6.0,
        6.0,
        cross_stroke,
        cross_under,
    );

    // 10px center ring + dot
    let center = work.center();
    painter.circle_stroke(
        center,
        5.0,
        Stroke::new(2.2_f32, guide_contrast_color(pal.accent, 0.25 * a)),
    );
    painter.circle_stroke(
        center,
        5.0,
        Stroke::new(1.2_f32, with_alpha(pal.accent, 0.55 * a)),
    );
    painter.circle_filled(center, 2.0, with_alpha(pal.accent, 0.75 * a));

    // Midline 8px ticks at 25% & 75% of each edge
    let tick_stroke = Stroke::new(1.2_f32, with_alpha(pal.accent, 0.45 * a));
    let tick_under = Stroke::new(2.2_f32, guide_contrast_color(pal.accent, 0.22 * a));
    for frac in [0.25_f32, 0.75] {
        let tx = work.left() + work.width() * frac;
        let ty = work.top() + work.height() * frac;
        for seg in [
            [Pos2::new(tx, work.top()), Pos2::new(tx, work.top() + 8.0)],
            [
                Pos2::new(tx, work.bottom() - 8.0),
                Pos2::new(tx, work.bottom()),
            ],
            [Pos2::new(work.left(), ty), Pos2::new(work.left() + 8.0, ty)],
            [
                Pos2::new(work.right() - 8.0, ty),
                Pos2::new(work.right(), ty),
            ],
        ] {
            painter.line_segment(seg, tick_under);
            painter.line_segment(seg, tick_stroke);
        }
    }

    // === 3. LANDING PREVIEW ("GHOST") + "CENTER" DETENT CHIP ===
    if let (Some(ms), Some(g_rect)) = (active_snap, ghost_local) {
        let g_a = (0.55 + 0.45 * ms.strength) * fade_alpha;
        painter.rect_filled(
            g_rect,
            CornerRadius::same(16),
            with_alpha(pal.accent, 0.08 * g_a * int_mul),
        );
        draw_dashed_rounded_rect(
            painter,
            g_rect.shrink(1.0),
            16.0,
            Stroke::new(2.5_f32, guide_contrast_color(pal.accent, 0.20 * g_a)),
        );
        draw_dashed_rounded_rect(
            painter,
            g_rect.shrink(1.0),
            16.0,
            Stroke::new(
                1.5_f32,
                with_alpha(pal.accent, 0.45 * g_a.max(0.35 * fade_alpha)),
            ),
        );

        if ms.snapped_center {
            let cg = painter.layout_no_wrap(
                "CENTER".to_owned(),
                FontId::new(9.5, font_semibold()),
                with_alpha(pal.accent, fade_alpha),
            );
            let cw = cg.size().x + 12.0;
            let ch = 18.0;
            let c_pos = match ms.edge {
                DockEdge::Top => Pos2::new(g_rect.center().x, g_rect.bottom() + 14.0),
                DockEdge::Bottom => Pos2::new(g_rect.center().x, g_rect.top() - 14.0),
                DockEdge::Left => Pos2::new(g_rect.right() + cw * 0.5 + 8.0, g_rect.center().y),
                DockEdge::Right => Pos2::new(g_rect.left() - cw * 0.5 - 8.0, g_rect.center().y),
            };
            let cr = Rect::from_center_size(c_pos, Vec2::new(cw, ch));
            painter.rect(
                cr,
                CornerRadius::same(9),
                with_alpha(pal.bg_window, fade_alpha * 0.92),
                Stroke::new(1.0_f32, with_alpha(pal.accent, fade_alpha * 0.80)),
                StrokeKind::Inside,
            );
            painter.galley(
                Pos2::new(cr.left() + 6.0, cr.center().y - cg.size().y * 0.5),
                cg,
                Color32::TRANSPARENT,
            );
        }
    }

    // === 4. LIVE POSITION READOUT CHIP (16px below-right of blob, flipping cleanly near borders) ===
    if !readout.is_empty() {
        let rg = painter.layout_no_wrap(
            readout.to_owned(),
            FontId::new(11.0, FontFamily::Monospace),
            with_alpha(pal.text_primary, fade_alpha),
        );
        let rw = rg.size().x + 16.0;
        let rh = 24.0;
        let mut rx = blob_rect.right() + 16.0;
        let mut ry = blob_rect.bottom() + 16.0;
        if rx + rw > work.right() - 8.0 {
            rx = (blob_rect.left() - 16.0 - rw).max(work.left() + 8.0);
        }
        if ry + rh > work.bottom() - 8.0 {
            ry = (blob_rect.top() - 16.0 - rh).max(work.top() + 8.0);
        }
        let chip = Rect::from_min_size(Pos2::new(rx, ry), Vec2::new(rw, rh));
        painter.rect(
            chip,
            CornerRadius::same(10),
            with_alpha(pal.bg_window, fade_alpha * 0.94),
            Stroke::new(1.0_f32, with_alpha(pal.accent, fade_alpha * 0.55)),
            StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(chip.left() + 8.0, chip.center().y - rg.size().y * 0.5),
            rg,
            Color32::TRANSPARENT,
        );
    }
}

/// Thin accent chevron pinned at the work-area edge pointing toward an off-screen cursor.
pub(crate) fn draw_offscreen_chevron(
    painter: &egui::Painter,
    work: Rect,
    cursor_local: Pos2,
    pal: &Palette,
    alpha: f32,
) {
    let clamped = Pos2::new(
        cursor_local
            .x
            .clamp(work.left() + 14.0, work.right() - 14.0),
        cursor_local
            .y
            .clamp(work.top() + 14.0, work.bottom() - 14.0),
    );
    let dir_raw = cursor_local - clamped;
    let len = dir_raw.length();
    if len < 1.0 {
        return;
    }
    let dir = dir_raw / len;
    let perp = Vec2::new(-dir.y, dir.x);
    let tip = clamped + dir * 8.0;
    let left = clamped - dir * 2.0 + perp * 7.0;
    let right = clamped - dir * 2.0 - perp * 7.0;
    painter.add(Shape::line(
        vec![left, tip, right],
        Stroke::new(3.2_f32, guide_contrast_color(pal.accent, alpha * 0.45)),
    ));
    painter.add(Shape::line(
        vec![left, tip, right],
        Stroke::new(1.8_f32, with_alpha(pal.accent, alpha)),
    ));
}
