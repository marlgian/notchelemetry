use crate::config::{Palette, PillMetrics};
use crate::telemetry::{TelemetrySnapshot, MASK_ALL, MASK_BATTERY, MASK_GPU, MASK_NET};
use eframe::egui::Color32;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub(crate) fn compute_sample_mask(is_open: bool, metrics: &PillMetrics) -> u8 {
    if is_open {
        MASK_ALL
    } else {
        let mut mask = 0u8;
        if metrics.gpu_percent {
            mask |= MASK_GPU;
        }
        if metrics.net {
            mask |= MASK_NET;
        }
        if metrics.battery {
            mask |= MASK_BATTERY;
        }
        mask
    }
}

pub(crate) fn effective_pill_metrics(metrics: &PillMetrics, has_battery: bool) -> PillMetrics {
    let mut m = *metrics;
    if !has_battery {
        m.battery = false;
    }
    m.ensure_at_least_one();
    m
}

pub(crate) fn format_rate_compact(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1}M", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.0}K", bps / 1024.0)
    } else {
        format!("{:.0}B", bps)
    }
}

pub(crate) fn format_vram_mb(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.0} MB", mb)
    }
}

pub(crate) fn pill_readout_key(snap: &TelemetrySnapshot, metrics: &PillMetrics) -> u64 {
    let m = effective_pill_metrics(metrics, snap.battery.is_some());
    let mut h = DefaultHasher::new();
    m.hash(&mut h);
    if m.cpu_percent {
        (snap.cpu_percent.round().clamp(0.0, 200.0) as u32).hash(&mut h);
    }
    if m.temp_c {
        snap.temp_c
            .map(|t| (t.round().clamp(0.0, 250.0) as u32) + 1)
            .unwrap_or(0)
            .hash(&mut h);
    }
    if m.cpu_ghz {
        let ghz = if snap.cpu_mhz >= 1000.0 {
            (snap.cpu_mhz / 100.0).round().clamp(0.0, 1000.0) as u32
        } else {
            0
        };
        ghz.hash(&mut h);
    }
    if m.ram {
        (snap.ram_used_gb * 10.0)
            .round()
            .clamp(0.0, 10000.0)
            .to_bits()
            .hash(&mut h);
    }
    if m.gpu_percent {
        snap.gpu_percent
            .map(|g| (g.round().clamp(0.0, 100.0) as u32) + 1)
            .unwrap_or(0)
            .hash(&mut h);
    }
    if m.net {
        format_rate_compact(snap.net_rx_bps).hash(&mut h);
        format_rate_compact(snap.net_tx_bps).hash(&mut h);
    }
    if m.battery {
        if let Some(ref b) = snap.battery {
            b.percent.hash(&mut h);
            b.charging.hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{}d {}h", days, hours)
    } else if hours > 0 {
        format!("{}h {:02}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}

pub(crate) fn format_rate(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub(crate) fn temp_status(temp: Option<f32>, pal: &Palette) -> (&'static str, Color32) {
    match temp {
        Some(t) if t >= 85.0 => ("Throttling risk", pal.semantic_crit),
        Some(t) if t >= 72.0 => ("Warm", pal.semantic_warn),
        Some(_) => ("Normal", pal.semantic_ok),
        None => ("No sensor", pal.text_muted),
    }
}

pub(crate) fn ram_color(pct: f32, pal: &Palette) -> Color32 {
    if pct >= 88.0 {
        pal.semantic_crit
    } else if pct >= 75.0 {
        pal.semantic_warn
    } else {
        pal.accent
    }
}

pub(crate) fn disk_color(pct: f32, pal: &Palette) -> Color32 {
    if pct >= 90.0 {
        pal.semantic_crit
    } else if pct >= 80.0 {
        pal.semantic_warn
    } else {
        pal.semantic_ok
    }
}
