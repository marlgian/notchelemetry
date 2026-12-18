use crate::config::{DockEdge, Palette};
use crate::ui::themes::font_semibold;
use crate::ui::{lerp, lerp_color, with_alpha, CARD_RADIUS};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Mesh, Pos2, Rect, Sense, Shape,
    Stroke, StrokeKind, Vec2,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub(crate) fn draw_tonal_card(painter: &egui::Painter, rect: Rect, pal: &Palette, alpha: f32) {
    painter.rect_filled(
        rect,
        CornerRadius::same(CARD_RADIUS),
        with_alpha(pal.bg_card, alpha),
    );
    let inset = CARD_RADIUS as f32 * 0.75;
    painter.line_segment(
        [
            Pos2::new(rect.left() + inset, rect.top() + 0.5),
            Pos2::new(rect.right() - inset, rect.top() + 0.5),
        ],
        Stroke::new(1.0_f32, pal.top_highlight(alpha)),
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_segmented_control(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    track_rect: Rect,
    labels: &[&str],
    active_idx: usize,
    pal: &Palette,
    alpha: f32,
    id: &str,
) -> Option<usize> {
    ui.painter().rect_filled(
        track_rect,
        CornerRadius::same(11),
        with_alpha(pal.bg_raised, alpha),
    );

    let n = labels.len().max(1);
    let slide_idx =
        ctx.animate_value_with_time(egui::Id::new((id, "slide")), active_idx as f32, 0.22);

    let inner_pad = 3.0;
    let seg_w = (track_rect.width() - inner_pad * 2.0) / (n as f32);
    let seg_h = track_rect.height() - inner_pad * 2.0;

    let indicator_rect = Rect::from_min_size(
        Pos2::new(
            track_rect.left() + inner_pad + slide_idx * seg_w,
            track_rect.top() + inner_pad,
        ),
        Vec2::new(seg_w, seg_h),
    );
    ui.painter().rect_filled(
        indicator_rect,
        CornerRadius::same(8),
        with_alpha(pal.bg_card, alpha),
    );
    ui.painter().line_segment(
        [
            Pos2::new(indicator_rect.left() + 8.0, indicator_rect.top() + 0.5),
            Pos2::new(indicator_rect.right() - 8.0, indicator_rect.top() + 0.5),
        ],
        Stroke::new(1.0_f32, pal.top_highlight(alpha)),
    );

    let mut clicked_idx = None;
    for (i, label) in labels.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(
                track_rect.left() + inner_pad + (i as f32) * seg_w,
                track_rect.top() + inner_pad,
            ),
            Vec2::new(seg_w, seg_h),
        );
        let resp = ui.interact(r, ui.id().with((id, i)), Sense::click());
        let active = active_idx == i;
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            *label,
            FontId::new(
                11.5,
                if active {
                    font_semibold()
                } else {
                    FontFamily::Proportional
                },
            ),
            with_alpha(
                if active || resp.hovered() {
                    pal.text_primary
                } else {
                    pal.text_secondary
                },
                alpha,
            ),
        );
        if resp.clicked() {
            clicked_idx = Some(i);
        }
    }
    clicked_idx
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_circle_icon_btn<F>(
    ui: &mut egui::Ui,
    rect: Rect,
    active: bool,
    pal: &Palette,
    alpha: f32,
    id: &str,
    tooltip: &str,
    draw_fn: F,
) -> bool
where
    F: FnOnce(&egui::Painter, Pos2, Color32),
{
    let resp = ui
        .interact(rect, ui.id().with(id), Sense::click())
        .on_hover_text(tooltip);

    let bg = if resp.is_pointer_button_down_on() {
        pal.pressed_fill(alpha)
    } else if active {
        with_alpha(pal.accent, alpha * 0.16)
    } else if resp.hovered() {
        pal.hover_fill(alpha)
    } else {
        Color32::TRANSPARENT
    };

    if bg != Color32::TRANSPARENT {
        ui.painter()
            .circle_filled(rect.center(), rect.width() * 0.5, bg);
    }

    let col = with_alpha(
        if active {
            pal.accent
        } else if resp.hovered() || resp.is_pointer_button_down_on() {
            pal.text_primary
        } else {
            pal.text_muted
        },
        alpha,
    );
    draw_fn(ui.painter(), rect.center(), col);
    resp.clicked()
}

pub(crate) fn draw_circle_color_picker(
    ui: &mut egui::Ui,
    label: &str,
    rgb: &mut [u8; 3],
    pal: &Palette,
    alpha: f32,
    id: &str,
) -> bool {
    let mut changed = false;
    let popup_id = ui.make_persistent_id(id);
    let (sw_rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let is_open = ui.memory(|m| m.is_popup_open(popup_id));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let center = sw_rect.center();
    if is_open {
        ui.painter().circle_stroke(
            center,
            11.5,
            Stroke::new(1.8_f32, with_alpha(pal.accent, alpha)),
        );
    } else if resp.hovered() {
        ui.painter()
            .circle_stroke(center, 11.5, Stroke::new(1.2_f32, pal.hairline(alpha)));
    }
    ui.painter().circle_filled(
        center,
        9.0,
        with_alpha(Color32::from_rgb(rgb[0], rgb[1], rgb[2]), alpha),
    );
    ui.painter()
        .circle_stroke(center, 9.0, Stroke::new(1.0_f32, pal.hairline(alpha)));

    ui.label(
        egui::RichText::new(label)
            .size(12.0)
            .color(with_alpha(pal.text_secondary, alpha)),
    );

    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(180.0);
            let mut col = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            if egui::color_picker::color_picker_color32(
                ui,
                &mut col,
                egui::color_picker::Alpha::Opaque,
            ) {
                *rgb = [col.r(), col.g(), col.b()];
                changed = true;
            }
        },
    );

    changed
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_animated_toggle_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    rect: Rect,
    label: &str,
    enabled: bool,
    pal: &Palette,
    alpha: f32,
    id: &str,
) -> bool {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let t = ctx.animate_bool_with_time(ui.id().with((id, "anim")), enabled, 0.18);

    ui.painter().text(
        Pos2::new(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        with_alpha(
            if resp.hovered() {
                pal.text_primary
            } else {
                pal.text_secondary
            },
            alpha,
        ),
    );

    let pill_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 36.0, rect.center().y - 10.0),
        Vec2::new(36.0, 20.0),
    );
    let track_bg = lerp_color(pal.bg_raised, pal.accent, t);
    ui.painter().rect_filled(
        pill_rect,
        CornerRadius::same(10),
        with_alpha(track_bg, alpha),
    );

    let knob_x = lerp(pill_rect.left() + 10.0, pill_rect.right() - 10.0, t);
    let knob_col = lerp_color(pal.text_muted, Color32::WHITE, t);
    ui.painter().circle_filled(
        Pos2::new(knob_x, pill_rect.center().y),
        7.0,
        with_alpha(knob_col, alpha),
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_metric_toggle_chip(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    enabled: bool,
    locked: bool,
    pal: &Palette,
    alpha: f32,
    id: &str,
) -> bool {
    let sense = if locked {
        Sense::hover()
    } else {
        Sense::click()
    };
    let resp = ui.interact(rect, ui.id().with(id), sense);
    let bg = if enabled {
        with_alpha(pal.accent, alpha * 0.18)
    } else if resp.hovered() {
        with_alpha(pal.bg_raised, alpha * 0.95)
    } else {
        with_alpha(pal.bg_raised, alpha * 0.65)
    };
    let border = if enabled {
        Stroke::new(1.0_f32, with_alpha(pal.accent, alpha * 0.55))
    } else {
        Stroke::new(1.0_f32, pal.hairline(alpha * 0.6))
    };
    ui.painter()
        .rect(rect, CornerRadius::same(8), bg, border, StrokeKind::Inside);
    let text_col = if enabled {
        pal.accent
    } else if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_muted
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(10.5, font_semibold()),
        with_alpha(text_col, alpha),
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_ring_gauge(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke_w: f32,
    fraction: f32,
    fg_color: Color32,
    track_color: Color32,
    alpha: f32,
) {
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(stroke_w, with_alpha(track_color, alpha)),
    );

    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.005 {
        return;
    }

    let steps = ((frac * 36.0).ceil() as usize).max(4);
    let start = -FRAC_PI_2;
    let sweep = frac * TAU;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start + sweep * (i as f32 / steps as f32);
        pts.push(Pos2::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    painter.add(Shape::line(
        pts,
        Stroke::new(stroke_w, with_alpha(fg_color, alpha)),
    ));
}

pub(crate) fn draw_dashed_hline(
    painter: &egui::Painter,
    x0: f32,
    x1: f32,
    y: f32,
    dash: f32,
    gap: f32,
    stroke: Stroke,
) {
    let mut x = x0;
    while x < x1 {
        let end = (x + dash).min(x1);
        painter.line_segment([Pos2::new(x, y), Pos2::new(end, y)], stroke);
        x += dash + gap;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_gradient_bar_row(
    painter: &egui::Painter,
    origin: Pos2,
    width: f32,
    label: &str,
    right_text: &str,
    fraction: f32,
    fill_color: Color32,
    pal: &Palette,
    alpha: f32,
) {
    painter.text(
        origin,
        Align2::LEFT_TOP,
        label,
        FontId::new(10.5, font_semibold()),
        with_alpha(pal.text_muted, alpha),
    );
    painter.text(
        Pos2::new(origin.x + width, origin.y - 1.0),
        Align2::RIGHT_TOP,
        right_text,
        FontId::new(12.0, FontFamily::Monospace),
        with_alpha(pal.text_primary, alpha),
    );

    let bar_h = 6.0;
    let bar_rect = Rect::from_min_size(
        Pos2::new(origin.x, origin.y + 17.0),
        Vec2::new(width, bar_h),
    );
    painter.rect_filled(
        bar_rect,
        CornerRadius::same(3),
        with_alpha(pal.bg_raised, alpha),
    );

    let frac = fraction.clamp(0.0, 1.0);
    let fill_w = (width * frac).max(if frac > 0.005 { 6.0 } else { 0.0 });
    if fill_w > 0.5 {
        let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_h));
        let start_col = with_alpha(fill_color, alpha * 0.72);
        let end_col = with_alpha(fill_color, alpha);

        let r = bar_h * 0.5;
        painter.circle_filled(
            Pos2::new(fill_rect.left() + r, fill_rect.center().y),
            r,
            start_col,
        );
        painter.circle_filled(
            Pos2::new(fill_rect.right() - r, fill_rect.center().y),
            r,
            end_col,
        );
        if fill_w > bar_h {
            let mut mesh = Mesh::default();
            let l = fill_rect.left() + r;
            let ri = fill_rect.right() - r;
            mesh.colored_vertex(Pos2::new(l, fill_rect.top()), start_col);
            mesh.colored_vertex(Pos2::new(ri, fill_rect.top()), end_col);
            mesh.colored_vertex(Pos2::new(ri, fill_rect.bottom()), end_col);
            mesh.colored_vertex(Pos2::new(l, fill_rect.bottom()), start_col);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
        }
    }
}

pub(crate) fn draw_metric_chip<F>(
    painter: &egui::Painter,
    rect: Rect,
    value: &str,
    icon_col: Color32,
    pal: &Palette,
    alpha: f32,
    draw_icon: F,
) where
    F: FnOnce(&egui::Painter, Pos2, Color32),
{
    painter.rect_filled(
        rect,
        CornerRadius::same(10),
        with_alpha(pal.bg_raised, alpha),
    );
    draw_icon(
        painter,
        Pos2::new(rect.left() + 11.0, rect.center().y),
        with_alpha(icon_col, alpha),
    );
    painter.text(
        Pos2::new(rect.right() - 8.0, rect.center().y),
        Align2::RIGHT_CENTER,
        value,
        FontId::new(11.0, FontFamily::Monospace),
        with_alpha(pal.text_secondary, alpha),
    );
}

pub(crate) fn draw_dashed_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    stroke: Stroke,
) {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let mut poly = Vec::with_capacity(48);
    let add_arc = |pts: &mut Vec<Pos2>, center: Pos2, start: f32, end: f32| {
        let segs = 6;
        for i in 0..=segs {
            let a = start + (end - start) * (i as f32 / segs as f32);
            pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
        }
    };
    add_arc(
        &mut poly,
        Pos2::new(rect.left() + r, rect.top() + r),
        PI,
        PI + FRAC_PI_2,
    );
    add_arc(
        &mut poly,
        Pos2::new(rect.right() - r, rect.top() + r),
        -FRAC_PI_2,
        0.0,
    );
    add_arc(
        &mut poly,
        Pos2::new(rect.right() - r, rect.bottom() - r),
        0.0,
        FRAC_PI_2,
    );
    add_arc(
        &mut poly,
        Pos2::new(rect.left() + r, rect.bottom() - r),
        FRAC_PI_2,
        PI,
    );
    if let Some(&first) = poly.first() {
        poly.push(first);
    }

    let dash_len = 5.0;
    let gap_len = 4.0;
    let period = dash_len + gap_len;
    let mut dist = 0.0_f32;
    for win in poly.windows(2) {
        let a = win[0];
        let b = win[1];
        let seg_len = a.distance(b);
        if seg_len < 0.01 {
            continue;
        }
        let dir = (b - a) / seg_len;
        let mut s = 0.0_f32;
        while s < seg_len {
            let phase = (dist + s) % period;
            if phase < dash_len {
                let step = (dash_len - phase).min(seg_len - s);
                painter.line_segment([a + dir * s, a + dir * (s + step)], stroke);
                s += step;
            } else {
                let step = (period - phase).min(seg_len - s);
                s += step;
            }
        }
        dist += seg_len;
    }
}

/// Draw border strictly along the FREE (non-bezel) contour of the notch so docked corners
/// never produce a dark mitered sliver/triangle outside the rounded corner on light or dark themes.
pub(crate) fn draw_free_contour_stroke(
    painter: &egui::Painter,
    pts: &[Pos2],
    rect: Rect,
    anchor_edge: Option<DockEdge>,
    stroke: Stroke,
) {
    let n = pts.len();
    if n < 3 {
        return;
    }
    let Some(edge) = anchor_edge else {
        painter.add(Shape::closed_line(pts.to_vec(), stroke));
        return;
    };
    let on_bezel = |p: Pos2| -> bool {
        match edge {
            DockEdge::Top => (p.y - rect.top()).abs() <= 1.25,
            DockEdge::Bottom => (p.y - rect.bottom()).abs() <= 1.25,
            DockEdge::Left => (p.x - rect.left()).abs() <= 1.25,
            DockEdge::Right => (p.x - rect.right()).abs() <= 1.25,
        }
    };
    // Find the first edge that is on the bezel so we can walk cleanly around the single open free contour
    let mut bezel_idx = None;
    for i in 0..n {
        if on_bezel(pts[i]) && on_bezel(pts[(i + 1) % n]) {
            bezel_idx = Some(i);
            break;
        }
    }
    if let Some(start_b) = bezel_idx {
        let mut open_chain = Vec::with_capacity(n);
        for k in 1..=n {
            let idx = (start_b + k) % n;
            let next = (start_b + k + 1) % n;
            if on_bezel(pts[idx]) && on_bezel(pts[next]) {
                open_chain.push(pts[idx]);
                if open_chain.len() >= 2 {
                    painter.add(Shape::line(std::mem::take(&mut open_chain), stroke));
                } else {
                    open_chain.clear();
                }
            } else {
                open_chain.push(pts[idx]);
            }
        }
        if open_chain.len() >= 2 {
            painter.add(Shape::line(open_chain, stroke));
        }
    } else {
        painter.add(Shape::closed_line(pts.to_vec(), stroke));
    }
}
