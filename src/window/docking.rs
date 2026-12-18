use crate::config::{DockEdge, PillMetrics};
use crate::physics::docked_slot_rect;
use crate::ui::metrics::effective_pill_metrics;
use crate::ui::{CARD_GAP, CARD_PAD, QL_COLS, QL_MAX_SHORTCUTS, QL_TILE_SIZE, WIN_PAD};
use eframe::egui::{Pos2, Rect, Vec2};

// Collapsed pill dimensions
pub(crate) const HORIZ_PILL_H: f32 = 32.0;
pub(crate) const VERT_PILL_W: f32 = 56.0;
/// Minimum top-level window width matching Windows `SM_CXMINTRACK` floor (~136px).
pub(crate) const MIN_WIN_W: f32 = 144.0;

// Expanded panel width
pub(crate) const EXPANDED_W: f32 = 356.0;

// Horizontal collapsed pill metric slot widths
pub(crate) const SLOT_W_CPU: f32 = 52.0;
pub(crate) const SLOT_W_TEMP: f32 = 56.0;
pub(crate) const SLOT_W_GHZ: f32 = 66.0;
pub(crate) const SLOT_W_RAM: f32 = 58.0;
pub(crate) const SLOT_W_GPU: f32 = 68.0;
pub(crate) const SLOT_W_NET: f32 = 104.0;
pub(crate) const SLOT_W_BAT: f32 = 54.0;

pub(crate) fn edge_inward_dir(edge: DockEdge) -> Vec2 {
    match edge {
        DockEdge::Top => Vec2::new(0.0, 1.0),
        DockEdge::Bottom => Vec2::new(0.0, -1.0),
        DockEdge::Left => Vec2::new(1.0, 0.0),
        DockEdge::Right => Vec2::new(-1.0, 0.0),
    }
}

pub(crate) fn collapsed_size(edge: DockEdge, metrics: &PillMetrics, has_battery: bool) -> Vec2 {
    let m = effective_pill_metrics(metrics, has_battery);
    match edge {
        DockEdge::Top | DockEdge::Bottom => {
            let mut w = 32.0 + 12.0; // left status dot + right padding
            if m.cpu_percent {
                w += SLOT_W_CPU;
            }
            if m.temp_c {
                w += SLOT_W_TEMP;
            }
            if m.cpu_ghz {
                w += SLOT_W_GHZ;
            }
            if m.ram {
                w += SLOT_W_RAM;
            }
            if m.gpu_percent {
                w += SLOT_W_GPU;
            }
            if m.net {
                w += SLOT_W_NET;
            }
            if m.battery {
                w += SLOT_W_BAT;
            }
            Vec2::new(w.max(88.0), HORIZ_PILL_H)
        }
        DockEdge::Left | DockEdge::Right => {
            let cells = usize::from(m.cpu_percent)
                + usize::from(m.temp_c)
                + usize::from(m.cpu_ghz)
                + usize::from(m.ram)
                + usize::from(m.gpu_percent)
                + if m.net { 2 } else { 0 }
                + usize::from(m.battery);
            let h = 29.0 + (cells.max(1) as f32) * 33.0 + 7.0;
            Vec2::new(VERT_PILL_W, h)
        }
    }
}

/// Compact OS window around the docked notch:
/// - `margin == 0.0` (collapsed & resting): exact pill rect -> zero transparent margin,
///   so `MousePassthrough(false)` covers ONLY the pill and the watcher thread blocks at 0% CPU!
/// - `margin > 0.0` (expanded / animating): leaves room for spring overshoot & ripples.
pub(crate) fn compact_dock_window_rect(
    work: Rect,
    edge: DockEdge,
    ratio: f32,
    content_sz: Vec2,
    margin: f32,
) -> Rect {
    // Windows enforces a minimum top-level window width (~136px via SM_CXMINTRACK).
    // Respecting that floor here keeps `win_rect` strictly synchronized with the real HWND
    // so narrow vertical Right-docked pills sit pixel-flush against the right screen edge!
    let slot = docked_slot_rect(work, edge, ratio, content_sz);
    let (w, h) = if margin <= 0.5 {
        (content_sz.x.max(MIN_WIN_W), content_sz.y)
    } else {
        match edge {
            DockEdge::Top | DockEdge::Bottom => (
                (content_sz.x + margin * 2.0).max(MIN_WIN_W),
                content_sz.y + margin,
            ),
            DockEdge::Left | DockEdge::Right => (
                (content_sz.x + margin).max(MIN_WIN_W),
                content_sz.y + margin * 2.0,
            ),
        }
    };
    let win_sz = Vec2::new(w.min(work.width()), h.min(work.height()));
    let (x, y) = match edge {
        DockEdge::Top => (
            (slot.center().x - win_sz.x * 0.5)
                .clamp(work.left(), (work.right() - win_sz.x).max(work.left())),
            work.top(),
        ),
        DockEdge::Bottom => (
            (slot.center().x - win_sz.x * 0.5)
                .clamp(work.left(), (work.right() - win_sz.x).max(work.left())),
            work.bottom() - win_sz.y,
        ),
        DockEdge::Left => (
            work.left(),
            (slot.center().y - win_sz.y * 0.5)
                .clamp(work.top(), (work.bottom() - win_sz.y).max(work.top())),
        ),
        DockEdge::Right => (
            work.right() - win_sz.x,
            (slot.center().y - win_sz.y * 0.5)
                .clamp(work.top(), (work.bottom() - win_sz.y).max(work.top())),
        ),
    };
    Rect::from_min_size(
        Pos2::new(x.round(), y.round()),
        Vec2::new(win_sz.x.round(), win_sz.y.round()),
    )
}

pub(crate) fn quick_launch_rows(shortcut_count: usize) -> usize {
    let slots =
        (shortcut_count + usize::from(shortcut_count < QL_MAX_SHORTCUTS)).min(QL_MAX_SHORTCUTS);
    slots.max(1).div_ceil(QL_COLS)
}

pub(crate) fn compute_expanded_height(
    show_settings: bool,
    custom_theme: bool,
    has_gpu: bool,
    has_battery: bool,
    shortcut_count: usize,
) -> f32 {
    let header_h = 28.0 + 12.0;
    if show_settings {
        let theme_h = if custom_theme { 196.0 } else { 96.0 };
        let pill_h = 98.0;
        let physics_h = 72.0;
        let guides_h = 176.0;
        let sys_h = 136.0;
        let footer_h = 38.0;
        WIN_PAD * 2.0
            + header_h
            + theme_h
            + CARD_GAP
            + pill_h
            + CARD_GAP
            + physics_h
            + CARD_GAP
            + guides_h
            + CARD_GAP
            + sys_h
            + 12.0
            + footer_h
    } else {
        let hero_h = 94.0;
        let chart_h = 114.0;
        let bars_h =
            130.0 + if has_gpu { 34.0 } else { 0.0 } + if has_battery { 34.0 } else { 0.0 };
        let ql_rows = quick_launch_rows(shortcut_count);
        let ql_h =
            CARD_PAD * 2.0 + 18.0 + (ql_rows as f32) * QL_TILE_SIZE + ((ql_rows - 1) as f32) * 8.0;
        WIN_PAD * 2.0 + header_h + hero_h + CARD_GAP + chart_h + CARD_GAP + bars_h + CARD_GAP + ql_h
    }
}
