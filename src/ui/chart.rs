use crate::config::Palette;
use crate::ui::components::{draw_dashed_hline, draw_tonal_card};
use crate::ui::themes::font_semibold;
use crate::ui::{with_alpha, CARD_PAD};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Galley, Mesh, Pos2, Rect, Shape,
    Stroke, Vec2,
};
use std::collections::VecDeque;
use std::sync::Arc;

/// Cached CPU chart spline, gradient fill mesh, and peak badge (rebuilt strictly at 1 Hz or on theme/rect change).
pub(crate) struct ChartCache {
    version: u64,
    plot_rect: Rect,
    accent: Color32,
    text_secondary: Color32,
    alpha_q: i32,
    raw_points: Vec<Pos2>,
    smooth_pts: Vec<Pos2>,
    mesh: Mesh,
    peak_galley: Option<Arc<Galley>>,
}

impl Default for ChartCache {
    fn default() -> Self {
        Self {
            version: 0,
            plot_rect: Rect::NOTHING,
            accent: Color32::TRANSPARENT,
            text_secondary: Color32::TRANSPARENT,
            alpha_q: -1,
            raw_points: Vec::new(),
            smooth_pts: Vec::new(),
            mesh: Mesh::default(),
            peak_galley: None,
        }
    }
}

fn sample_catmull_rom(pts: &[Pos2], subdivisions: usize, min_y: f32, max_y: f32) -> Vec<Pos2> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let n = pts.len();
    let mut out = Vec::with_capacity((n - 1) * subdivisions + 1);
    for i in 0..(n - 1) {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 >= n { pts[n - 1] } else { pts[i + 2] };

        for s in 0..subdivisions {
            let t = s as f32 / subdivisions as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(Pos2::new(x, y.clamp(min_y, max_y)));
        }
    }
    out.push(pts[n - 1]);
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_cpu_chart(
    painter: &egui::Painter,
    cache: &mut ChartCache,
    telem_version: u64,
    rect: Rect,
    history: &VecDeque<f32>,
    hover_pos: Option<Pos2>,
    pal: &Palette,
    alpha: f32,
) {
    draw_tonal_card(painter, rect, pal, alpha);

    painter.text(
        Pos2::new(rect.left() + CARD_PAD, rect.top() + 12.0),
        Align2::LEFT_TOP,
        "CPU LOAD",
        FontId::new(10.5, font_semibold()),
        with_alpha(pal.text_muted, alpha),
    );

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + CARD_PAD, rect.top() + 34.0),
        Pos2::new(rect.right() - CARD_PAD, rect.bottom() - 12.0),
    );

    let alpha_q = (alpha * 50.0).round() as i32;
    let rect_same = (cache.plot_rect.min.x - plot.min.x).abs() < 0.25
        && (cache.plot_rect.min.y - plot.min.y).abs() < 0.25
        && (cache.plot_rect.max.x - plot.max.x).abs() < 0.25
        && (cache.plot_rect.max.y - plot.max.y).abs() < 0.25;
    let cache_valid = cache.version == telem_version
        && rect_same
        && cache.accent == pal.accent
        && cache.text_secondary == pal.text_secondary
        && cache.alpha_q == alpha_q
        && cache.peak_galley.is_some();

    const CHART_SLOTS: usize = 60;
    let n = history.len().min(CHART_SLOTS);
    let step_x = plot.width() / (CHART_SLOTS - 1) as f32;
    let start_slot = CHART_SLOTS.saturating_sub(n);

    if !cache_valid {
        cache.version = telem_version;
        cache.plot_rect = plot;
        cache.accent = pal.accent;
        cache.text_secondary = pal.text_secondary;
        cache.alpha_q = alpha_q;

        let peak = history.iter().copied().fold(0.0_f32, f32::max);
        let peak_text = format!("Peak {:.0}%", peak);
        cache.peak_galley = Some(painter.layout_no_wrap(
            peak_text,
            FontId::new(10.5, FontFamily::Monospace),
            with_alpha(pal.text_secondary, alpha),
        ));

        cache.raw_points.clear();
        cache.smooth_pts.clear();
        cache.mesh = Mesh::default();

        if n >= 1 {
            let skip = history.len().saturating_sub(CHART_SLOTS);
            cache.raw_points.reserve(n);
            for (i, &v) in history.iter().skip(skip).enumerate() {
                let x = plot.left() + (start_slot + i) as f32 * step_x;
                let y = plot.bottom() - (v.clamp(0.0, 100.0) / 100.0) * plot.height();
                cache.raw_points.push(Pos2::new(x, y));
            }
        }

        if n >= 2 {
            cache.smooth_pts = sample_catmull_rom(&cache.raw_points, 3, plot.top(), plot.bottom());
            let smooth_len = cache.smooth_pts.len();
            let fade_left = n < CHART_SLOTS;
            let fade_pts = (smooth_len as f32 * 0.30).clamp(3.0, 12.0);
            let edge_fade = |idx: usize| -> f32 {
                if !fade_left {
                    1.0
                } else {
                    let t = (idx as f32 / fade_pts).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                }
            };

            let bot_col =
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 0);
            for i in 0..smooth_len.saturating_sub(1) {
                let p0 = cache.smooth_pts[i];
                let p1 = cache.smooth_pts[i + 1];
                let b0 = Pos2::new(p0.x, plot.bottom());
                let b1 = Pos2::new(p1.x, plot.bottom());
                let top_col0 = with_alpha(pal.accent, alpha * 0.35 * edge_fade(i));
                let top_col1 = with_alpha(pal.accent, alpha * 0.35 * edge_fade(i + 1));
                let base = cache.mesh.vertices.len() as u32;
                cache.mesh.colored_vertex(p0, top_col0);
                cache.mesh.colored_vertex(p1, top_col1);
                cache.mesh.colored_vertex(b1, bot_col);
                cache.mesh.colored_vertex(b0, bot_col);
                cache.mesh.add_triangle(base, base + 1, base + 2);
                cache.mesh.add_triangle(base, base + 2, base + 3);
            }
        }
    }

    if let Some(ref peak_galley) = cache.peak_galley {
        let chip_w = peak_galley.size().x + 12.0;
        let chip_h = 18.0;
        let chip_rect = Rect::from_min_size(
            Pos2::new(rect.right() - CARD_PAD - chip_w, rect.top() + 9.0),
            Vec2::new(chip_w, chip_h),
        );
        painter.rect_filled(
            chip_rect,
            CornerRadius::same(9),
            with_alpha(pal.bg_raised, alpha),
        );
        painter.galley(
            Pos2::new(
                chip_rect.left() + 6.0,
                chip_rect.center().y - peak_galley.size().y * 0.5,
            ),
            peak_galley.clone(),
            Color32::TRANSPARENT,
        );
    }

    let grid_stroke = Stroke::new(1.0_f32, pal.gridline(alpha));
    for frac in [0.25_f32, 0.50, 0.75] {
        let y = plot.bottom() - frac * plot.height();
        draw_dashed_hline(painter, plot.left(), plot.right(), y, 3.0, 4.0, grid_stroke);
    }

    if n == 0 || cache.raw_points.len() != n {
        return;
    }

    if !cache.mesh.vertices.is_empty() {
        painter.add(Shape::mesh(cache.mesh.clone()));
    }
    if cache.smooth_pts.len() >= 2 {
        if n < CHART_SLOTS {
            let smooth_len = cache.smooth_pts.len();
            let fade_pts = (smooth_len as f32 * 0.30).clamp(3.0, 12.0);
            let fade_end = (fade_pts.ceil() as usize).min(smooth_len - 1);
            for i in 0..fade_end {
                let t = ((i as f32 + 0.5) / fade_pts).clamp(0.0, 1.0);
                let f = t * t * (3.0 - 2.0 * t);
                painter.line_segment(
                    [cache.smooth_pts[i], cache.smooth_pts[i + 1]],
                    Stroke::new(1.75_f32, with_alpha(pal.accent, alpha * f)),
                );
            }
            if fade_end < smooth_len - 1 {
                painter.add(Shape::line(
                    cache.smooth_pts[fade_end..].to_vec(),
                    Stroke::new(1.75_f32, with_alpha(pal.accent, alpha)),
                ));
            }
        } else {
            painter.add(Shape::line(
                cache.smooth_pts.clone(),
                Stroke::new(1.75_f32, with_alpha(pal.accent, alpha)),
            ));
        }
    }

    if let Some(&last_pt) = cache.raw_points.last() {
        painter.circle_filled(last_pt, 6.5, with_alpha(pal.accent, alpha * 0.22));
        painter.circle_filled(last_pt, 3.0, with_alpha(pal.accent, alpha));
    }

    if let Some(hp) = hover_pos {
        let first_x = cache.raw_points[0].x;
        if plot.contains(hp) && hp.x >= first_x - step_x * 0.5 {
            let slot = ((hp.x - plot.left()) / step_x).round() as isize;
            let idx = (slot - start_slot as isize).clamp(0, (n - 1) as isize) as usize;
            let skip = history.len().saturating_sub(CHART_SLOTS);
            let pt = cache.raw_points[idx];
            let val = history[skip + idx];
            let secs_ago = (n - 1).saturating_sub(idx);
            let time_str = if secs_ago == 0 {
                "now".to_owned()
            } else {
                format!("-{}s", secs_ago)
            };

            painter.line_segment(
                [Pos2::new(pt.x, plot.top()), Pos2::new(pt.x, plot.bottom())],
                Stroke::new(1.0_f32, pal.hairline(alpha)),
            );
            painter.circle_filled(pt, 5.5, with_alpha(pal.accent, alpha * 0.25));
            painter.circle_filled(pt, 3.0, with_alpha(pal.accent, alpha));

            let tip_text = format!("{:.0}% · {}", val, time_str);
            let tip_galley = painter.layout_no_wrap(
                tip_text,
                FontId::new(10.5, FontFamily::Monospace),
                with_alpha(pal.text_primary, alpha),
            );
            let tip_w = tip_galley.size().x + 12.0;
            let tip_h = 19.0;
            let tip_x = (pt.x - tip_w * 0.5).clamp(plot.left(), plot.right() - tip_w);
            let tip_y = plot.top();
            let tip_rect = Rect::from_min_size(Pos2::new(tip_x, tip_y), Vec2::new(tip_w, tip_h));
            painter.rect_filled(
                tip_rect,
                CornerRadius::same(7),
                with_alpha(pal.bg_raised, alpha * 0.96),
            );
            painter.galley(
                Pos2::new(
                    tip_rect.left() + 6.0,
                    tip_rect.center().y - tip_galley.size().y * 0.5,
                ),
                tip_galley,
                Color32::TRANSPARENT,
            );
        }
    }
}
