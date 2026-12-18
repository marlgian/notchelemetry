use crate::config::{launch_shortcut, pick_app_file, AppShortcut, Palette};
use crate::icons::{self, IconLoader};
use crate::physics::Ripple;
use crate::ui::components::{draw_dashed_rounded_rect, draw_tonal_card};
use crate::ui::themes::font_semibold;
use crate::ui::{
    first_letter, lerp, lerp_color, with_alpha, CARD_PAD, QL_COLS, QL_ICON_SIZE, QL_MAX_SHORTCUTS,
    QL_TILE_SIZE,
};
use crate::window::quick_launch_rows;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Vec2,
};
use std::collections::HashMap;

pub(crate) enum CachedIcon {
    Loading,
    Loaded(TextureHandle),
    Failed,
}

pub(crate) struct QuickLaunchState<'a> {
    pub(crate) shortcuts: &'a mut Vec<AppShortcut>,
    pub(crate) icon_cache: &'a mut HashMap<String, CachedIcon>,
    pub(crate) icon_loader: &'a IconLoader,
    pub(crate) physics_enabled: bool,
    pub(crate) win_offset: Vec2,
    pub(crate) ripples: &'a mut Vec<Ripple>,
    pub(crate) dialog_open: &'a mut bool,
}

/// Renders the Quick Launch card. Returns `true` if `shortcuts` was modified and should be persisted.
pub(crate) fn render_quick_launch(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    width: f32,
    state: &mut QuickLaunchState<'_>,
    pal: &Palette,
    ql_a: f32,
    ql_slide: f32,
) -> bool {
    let mut changed = false;
    let ql_rows = quick_launch_rows(state.shortcuts.len());
    let ql_h =
        CARD_PAD * 2.0 + 18.0 + (ql_rows as f32) * QL_TILE_SIZE + ((ql_rows - 1) as f32) * 8.0;
    let (ql_rect, _) = ui.allocate_exact_size(Vec2::new(width, ql_h), Sense::hover());

    if ql_a <= 0.01 {
        return false;
    }

    let ql_rect = ql_rect.translate(Vec2::new(0.0, ql_slide));
    draw_tonal_card(ui.painter(), ql_rect, pal, ql_a);

    ui.painter().text(
        Pos2::new(ql_rect.left() + CARD_PAD, ql_rect.top() + 12.0),
        Align2::LEFT_TOP,
        "QUICK LAUNCH",
        FontId::new(10.5, font_semibold()),
        with_alpha(pal.text_muted, ql_a),
    );
    ui.painter().text(
        Pos2::new(ql_rect.right() - CARD_PAD, ql_rect.top() + 12.0),
        Align2::RIGHT_TOP,
        if state.shortcuts.is_empty() {
            "Click + to add"
        } else {
            "Right-click removes"
        },
        FontId::new(10.0, FontFamily::Proportional),
        with_alpha(pal.text_muted, ql_a * 0.85),
    );

    let inner_w = ql_rect.width() - CARD_PAD * 2.0;
    let col_gap = (inner_w - (QL_COLS as f32) * QL_TILE_SIZE) / ((QL_COLS - 1) as f32);
    let grid_top = ql_rect.top() + CARD_PAD + 18.0;

    let mut remove_idx: Option<usize> = None;
    let count = state.shortcuts.len().min(QL_MAX_SHORTCUTS);

    for idx in 0..count {
        let sc_name = state.shortcuts[idx].name.clone();
        let sc_path = state.shortcuts[idx].path.clone();

        if !state.icon_cache.contains_key(&sc_path) {
            state
                .icon_cache
                .insert(sc_path.clone(), CachedIcon::Loading);
            state.icon_loader.request(sc_path.clone());
        }

        let col_i = idx % QL_COLS;
        let row_i = idx / QL_COLS;
        let base_rect = Rect::from_min_size(
            Pos2::new(
                ql_rect.left() + CARD_PAD + (col_i as f32) * (QL_TILE_SIZE + col_gap),
                grid_top + (row_i as f32) * (QL_TILE_SIZE + 8.0),
            ),
            Vec2::splat(QL_TILE_SIZE),
        );

        let resp = ui
            .interact(base_rect, ui.id().with(("sc_tile", idx)), Sense::click())
            .on_hover_text(format!(
                "{}\nClick to launch · Right-click to remove",
                sc_name
            ));

        let hover_t =
            ctx.animate_bool_with_time(ui.id().with(("sc_hover", idx)), resp.hovered(), 0.14);
        let scale = lerp(1.0, 1.06, hover_t);
        let draw_rect =
            Rect::from_center_size(base_rect.center(), Vec2::splat(QL_TILE_SIZE * scale));

        let bg = lerp_color(pal.bg_raised, with_alpha(pal.accent, 0.16), hover_t * 0.5);
        let border = if hover_t > 0.01 {
            Stroke::new(1.2_f32, with_alpha(pal.accent, ql_a * 0.55 * hover_t))
        } else {
            Stroke::NONE
        };

        ui.painter().rect(
            draw_rect,
            CornerRadius::same(12),
            with_alpha(bg, ql_a),
            border,
            StrokeKind::Inside,
        );

        match state.icon_cache.get(&sc_path) {
            Some(CachedIcon::Loaded(tex)) => {
                let icon_rect =
                    Rect::from_center_size(draw_rect.center(), Vec2::splat(QL_ICON_SIZE * scale));
                ui.painter().image(
                    tex.id(),
                    icon_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * ql_a).round() as u8),
                );
            }
            _ => {
                let badge_rect =
                    Rect::from_center_size(draw_rect.center(), Vec2::splat(QL_ICON_SIZE * scale));
                ui.painter().rect_filled(
                    badge_rect,
                    CornerRadius::same(8),
                    with_alpha(pal.accent, ql_a * 0.18),
                );
                ui.painter().text(
                    draw_rect.center(),
                    Align2::CENTER_CENTER,
                    first_letter(&sc_name),
                    FontId::new(14.0 * scale, font_semibold()),
                    with_alpha(pal.accent, ql_a),
                );
            }
        }

        if resp.clicked() {
            if state.physics_enabled {
                state.ripples.push(Ripple::new(
                    base_rect.center() + state.win_offset,
                    6.0,
                    32.0,
                    0.25,
                ));
            }
            launch_shortcut(&sc_path);
        }
        if resp.secondary_clicked() {
            remove_idx = Some(idx);
        }
    }

    if let Some(i) = remove_idx {
        let removed = state.shortcuts.remove(i);
        if !state.shortcuts.iter().any(|s| s.path == removed.path) {
            state.icon_cache.remove(&removed.path);
        }
        changed = true;
    }

    if state.shortcuts.len() < QL_MAX_SHORTCUTS {
        let idx = state.shortcuts.len();
        let col_i = idx % QL_COLS;
        let row_i = idx / QL_COLS;
        let add_rect = Rect::from_min_size(
            Pos2::new(
                ql_rect.left() + CARD_PAD + (col_i as f32) * (QL_TILE_SIZE + col_gap),
                grid_top + (row_i as f32) * (QL_TILE_SIZE + 8.0),
            ),
            Vec2::splat(QL_TILE_SIZE),
        );
        let add_resp = ui
            .interact(add_rect, ui.id().with("add_sc_btn"), Sense::click())
            .on_hover_text("Add app shortcut");

        let hover_t =
            ctx.animate_bool_with_time(ui.id().with("add_sc_hover"), add_resp.hovered(), 0.14);
        if hover_t > 0.01 {
            ui.painter().rect_filled(
                add_rect,
                CornerRadius::same(12),
                with_alpha(pal.bg_raised, ql_a * 0.7 * hover_t),
            );
        }
        let dash_col = lerp_color(pal.text_muted, pal.accent, hover_t);
        draw_dashed_rounded_rect(
            ui.painter(),
            add_rect.shrink(0.75),
            12.0,
            Stroke::new(1.2_f32, with_alpha(dash_col, ql_a * 0.65)),
        );
        icons::draw_plus(
            ui.painter(),
            add_rect.center(),
            14.0,
            with_alpha(lerp_color(pal.text_muted, pal.text_primary, hover_t), ql_a),
        );

        if add_resp.clicked() {
            *state.dialog_open = true;
            if let Some(sc) = pick_app_file() {
                state.shortcuts.push(sc);
                changed = true;
            }
            *state.dialog_open = false;
        }
    }

    changed
}
