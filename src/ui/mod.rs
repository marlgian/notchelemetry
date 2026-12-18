pub(crate) mod chart;
pub(crate) mod components;
pub(crate) mod dashboard;
pub(crate) mod drag_guides;
pub(crate) mod launcher;
pub(crate) mod metrics;
pub(crate) mod pill;
pub(crate) mod settings;
pub(crate) mod themes;

use eframe::egui::{self, Color32, Pos2, Rect};
use std::time::Duration;

// Design tokens (8px grid)
pub(crate) const WIN_PAD: f32 = 16.0;
pub(crate) const CARD_PAD: f32 = 14.0;
pub(crate) const CARD_GAP: f32 = 10.0;
pub(crate) const CARD_RADIUS: u8 = 16;

// Quick launch layout
pub(crate) const QL_TILE_SIZE: f32 = 44.0;
pub(crate) const QL_ICON_SIZE: f32 = 28.0;
pub(crate) const QL_COLS: usize = 6;
pub(crate) const QL_MAX_SHORTCUTS: usize = 12;

// Drag activation threshold (prevents clicks from triggering drag-snap)
pub(crate) const DRAG_START_THRESHOLD: f32 = 6.0;

pub(crate) use chart::ChartCache;
pub(crate) use launcher::CachedIcon;
pub(crate) use pill::PillGalleyCache;

/// In egui 0.31, `request_repaint()` passes `Duration::ZERO`, which sets `outstanding = 1`
/// and forces **two** consecutive frames/GL swaps for every single wake-up.
/// Using a 1ms delay skips the duplicate frame (while still firing immediately once
/// `predicted_dt` is subtracted inside egui), cutting resting idle UI/OpenGL CPU in half.
pub(crate) fn request_single_repaint(ctx: &egui::Context) {
    ctx.request_repaint_after(Duration::from_millis(1));
}

pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        lerp(a.r() as f32, b.r() as f32, t).round() as u8,
        lerp(a.g() as f32, b.g() as f32, t).round() as u8,
        lerp(a.b() as f32, b.b() as f32, t).round() as u8,
        lerp(a.a() as f32, b.a() as f32, t).round() as u8,
    )
}

pub(crate) fn with_alpha(c: Color32, factor: f32) -> Color32 {
    let a = ((c.a() as f32) * factor.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub(crate) fn snap_px(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

pub(crate) fn snap_rect(r: Rect, ppp: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(snap_px(r.min.x, ppp), snap_px(r.min.y, ppp)),
        Pos2::new(snap_px(r.max.x, ppp), snap_px(r.max.y, ppp)),
    )
}

pub(crate) fn first_letter(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('A')
        .to_uppercase()
        .to_string()
}

pub(crate) fn pill_alpha_for_t(t: f32) -> f32 {
    1.0 - smoothstep(0.00, 0.35, t)
}

pub(crate) fn dashboard_alpha_for_t(t: f32) -> f32 {
    smoothstep(0.15, 0.70, t)
}
