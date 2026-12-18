use crate::config::{DockEdge, Palette, PillMetrics};
use crate::telemetry::TelemetrySnapshot;
use crate::ui::metrics::{effective_pill_metrics, format_rate_compact, temp_status};
use crate::ui::themes::font_semibold;
use crate::ui::with_alpha;
use crate::window::{
    collapsed_size, SLOT_W_BAT, SLOT_W_CPU, SLOT_W_GHZ, SLOT_W_GPU, SLOT_W_NET, SLOT_W_RAM,
    SLOT_W_TEMP,
};
use eframe::egui::{self, Color32, FontFamily, FontId, Galley, Pos2, Rect};
use std::sync::Arc;

/// Cached pre-shaped text galleys for the collapsed pill so idle frames do ZERO font shaping.
#[derive(Default)]
pub(crate) struct PillGalleyCache {
    pub(crate) key: String,
    horiz_pairs: Vec<(Arc<Galley>, Option<Arc<Galley>>, f32)>,
    vert_pairs: Vec<(Arc<Galley>, Arc<Galley>)>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_collapsed_pill_cached(
    painter: &egui::Painter,
    cache: &mut PillGalleyCache,
    rect: Rect,
    edge: DockEdge,
    snap: &TelemetrySnapshot,
    metrics: &PillMetrics,
    dot_color: Color32,
    pal: &Palette,
    alpha: f32,
) {
    let eff = effective_pill_metrics(metrics, snap.battery.is_some());
    let (_, temp_color) = temp_status(snap.temp_c, pal);
    let r_color = if snap.ram_percent >= 88.0 {
        pal.semantic_crit
    } else if snap.ram_percent >= 75.0 {
        pal.semantic_warn
    } else {
        pal.text_primary
    };
    let g_color = match snap.gpu_percent {
        Some(g) if g >= 90.0 => pal.semantic_crit,
        Some(g) if g >= 75.0 => pal.semantic_warn,
        _ => pal.text_primary,
    };

    let cpu_str = format!("{:.0}", snap.cpu_percent);
    let (t_val, t_unit) = match snap.temp_c {
        Some(t) => (format!("{:.0}", t), "°C"),
        None => ("—".to_owned(), ""),
    };
    let (f_val, f_unit) = if snap.cpu_mhz >= 1000.0 {
        (format!("{:.1}", snap.cpu_mhz / 1000.0), "GHz")
    } else {
        ("—".to_owned(), "")
    };
    let ram_str = format!("{:.1}", snap.ram_used_gb);
    let (gpu_val, gpu_unit) = match snap.gpu_percent {
        Some(g) => (format!("{:.0}", g), "% GPU"),
        None => ("—".to_owned(), "GPU"),
    };
    let rx_compact = format_rate_compact(snap.net_rx_bps);
    let tx_compact = format_rate_compact(snap.net_tx_bps);
    let net_horiz = format!("↓{} ↑{}", rx_compact, tx_compact);
    let (bat_val, bat_unit, bat_col) = match snap.battery {
        Some(ref b) => {
            let col = if b.percent <= 15 && !b.charging {
                pal.semantic_crit
            } else if b.charging {
                pal.semantic_ok
            } else {
                pal.text_primary
            };
            let unit = if b.charging { "%+" } else { "%B" };
            (format!("{}", b.percent), unit, col)
        }
        None => ("—".to_owned(), "", pal.text_muted),
    };

    let alpha_q = (alpha * 50.0).round() as i32;
    let is_horiz = matches!(edge, DockEdge::Top | DockEdge::Bottom);
    let key = format!(
        "{}|{:?}|{}|{}|{}|{}|{}|{}|{}{}|{}|{:?}|{}",
        is_horiz,
        eff,
        cpu_str,
        t_val,
        f_val,
        ram_str,
        gpu_val,
        net_horiz,
        bat_val,
        bat_unit,
        alpha_q,
        pal.text_primary,
        pal.is_dark
    );

    if cache.key != key {
        cache.key = key;
        cache.horiz_pairs.clear();
        cache.vert_pairs.clear();

        let t_col = if snap.temp_c.map(|t| t >= 72.0).unwrap_or(false) {
            temp_color
        } else {
            pal.text_primary
        };

        if is_horiz {
            let mut items: Vec<(&str, &str, Color32, f32)> = Vec::new();
            if eff.cpu_percent {
                items.push((&cpu_str, "%", pal.text_primary, SLOT_W_CPU));
            }
            if eff.temp_c {
                items.push((&t_val, t_unit, t_col, SLOT_W_TEMP));
            }
            if eff.cpu_ghz {
                items.push((&f_val, f_unit, pal.text_secondary, SLOT_W_GHZ));
            }
            if eff.ram {
                items.push((&ram_str, "GB", r_color, SLOT_W_RAM));
            }
            if eff.gpu_percent {
                items.push((&gpu_val, gpu_unit, g_color, SLOT_W_GPU));
            }
            if eff.net {
                items.push((&net_horiz, "", pal.text_secondary, SLOT_W_NET));
            }
            if eff.battery {
                items.push((&bat_val, bat_unit, bat_col, SLOT_W_BAT));
            }
            for (v, u, col, slot_w) in items {
                let vg = painter.layout_no_wrap(
                    v.to_owned(),
                    FontId::new(11.5, FontFamily::Monospace),
                    with_alpha(col, alpha),
                );
                let ug = if !u.is_empty() {
                    Some(painter.layout_no_wrap(
                        u.to_owned(),
                        FontId::new(9.5, FontFamily::Proportional),
                        with_alpha(pal.text_muted, alpha),
                    ))
                } else {
                    None
                };
                cache.horiz_pairs.push((vg, ug, slot_w));
            }
        } else {
            let temp_v = match snap.temp_c {
                Some(t) => format!("{:.0}°", t),
                None => "—".to_owned(),
            };
            let freq_v = if snap.cpu_mhz >= 1000.0 {
                format!("{:.1}G", snap.cpu_mhz / 1000.0)
            } else {
                "—".to_owned()
            };
            let gpu_v = match snap.gpu_percent {
                Some(g) => format!("{:.0}%", g),
                None => "—".to_owned(),
            };
            let mut cells: Vec<(&str, String, Color32)> = Vec::new();
            if eff.cpu_percent {
                cells.push(("CPU", format!("{}%", cpu_str), pal.text_primary));
            }
            if eff.temp_c {
                cells.push(("TMP", temp_v, t_col));
            }
            if eff.cpu_ghz {
                cells.push(("CLK", freq_v, pal.text_secondary));
            }
            if eff.ram {
                cells.push(("RAM", format!("{}G", ram_str), r_color));
            }
            if eff.gpu_percent {
                cells.push(("GPU", gpu_v, g_color));
            }
            if eff.net {
                cells.push(("DN", rx_compact, pal.semantic_ok));
                cells.push(("UP", tx_compact, pal.accent));
            }
            if eff.battery {
                cells.push(("BAT", format!("{}%", bat_val), bat_col));
            }
            for (lbl, val, col) in cells {
                let lg = painter.layout_no_wrap(
                    lbl.to_owned(),
                    FontId::new(8.5, font_semibold()),
                    with_alpha(pal.text_muted, alpha),
                );
                let vg = painter.layout_no_wrap(
                    val,
                    FontId::new(11.0, FontFamily::Monospace),
                    with_alpha(col, alpha),
                );
                cache.vert_pairs.push((lg, vg));
            }
        }
    }

    let pill_sz = collapsed_size(edge, metrics, snap.battery.is_some());
    if is_horiz {
        let cy = rect.center().y;
        let left = rect.center().x - pill_sz.x * 0.5;
        let dot_pos = Pos2::new(left + 16.0, cy);
        painter.circle_filled(dot_pos, 6.0, with_alpha(dot_color, alpha * 0.18));
        painter.circle_filled(dot_pos, 3.0, with_alpha(dot_color, alpha));

        let mut x = left + 32.0;
        for (vg, ug, slot_w) in &cache.horiz_pairs {
            let vw = vg.size().x;
            let vh = vg.size().y;
            painter.galley(
                Pos2::new(x, cy - vh * 0.5),
                vg.clone(),
                Color32::TRANSPARENT,
            );
            if let Some(u) = ug {
                let uh = u.size().y;
                painter.galley(
                    Pos2::new(x + vw + 1.5, cy - uh * 0.5 + 0.5),
                    u.clone(),
                    Color32::TRANSPARENT,
                );
            }
            x += *slot_w;
        }
    } else {
        let cx = rect.center().x;
        let top = rect.center().y - pill_sz.y * 0.5;
        let dot_pos = Pos2::new(cx, top + 14.0);
        painter.circle_filled(dot_pos, 6.0, with_alpha(dot_color, alpha * 0.18));
        painter.circle_filled(dot_pos, 3.0, with_alpha(dot_color, alpha));

        for (i, (lg, vg)) in cache.vert_pairs.iter().enumerate() {
            let cell_top = top + 29.0 + (i as f32) * 33.0;
            painter.galley(
                Pos2::new(cx - lg.size().x * 0.5, cell_top + 4.0 - lg.size().y * 0.5),
                lg.clone(),
                Color32::TRANSPARENT,
            );
            painter.galley(
                Pos2::new(cx - vg.size().x * 0.5, cell_top + 18.0 - vg.size().y * 0.5),
                vg.clone(),
                Color32::TRANSPARENT,
            );
        }
    }
}
