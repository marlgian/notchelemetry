#![windows_subsystem = "windows"]

mod config;
mod icons;
mod monitor;
mod physics;
mod telemetry;

use config::{
    is_desktop_shortcut_present, is_fullscreen_active, is_startup_enabled,
    is_windows_animation_enabled, launch_shortcut, load_config, pick_app_file, save_config,
    set_config_dir_override, set_desktop_shortcut, set_startup_enabled, AppConfig, AppShortcut,
    DockEdge, GuideIntensity, Palette, PillMetrics, ThemeMode,
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Galley, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions,
    Vec2, ViewportCommand, ViewportId,
};
use icons::IconLoader;
use monitor::{
    enumerate_monitors, monitor_containing_point_px, primary_monitor, resolve_monitor,
    DisplayChangeWatcher, MonitorInfo,
};
use physics::{
    build_exact_rounded_rect, build_gooey_neck_polygon, clamp_blob_in_work_area,
    compute_magnetic_snap, docked_slot_rect, nearest_edge_slot, sample_rounded_rect_perimeter,
    GooeyBlob, MagneticSnap, Ripple, Spring, Spring2D, MAX_FRAME_DT, SNAP_RADIUS,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::hash::{Hash, Hasher};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};
use telemetry::{
    current_thread_cpu_us, TelemetryService, MASK_ALL, MASK_BATTERY, MASK_GPU, MASK_NET,
};
use windows::Win32::Foundation::{FILETIME, POINT};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

// Design tokens (8px grid)
const WIN_PAD: f32 = 16.0;
const CARD_PAD: f32 = 14.0;
const CARD_GAP: f32 = 10.0;
const CARD_RADIUS: u8 = 16;

// Collapsed pill dimensions
const HORIZ_PILL_H: f32 = 32.0;
const VERT_PILL_W: f32 = 56.0;
/// Minimum top-level window width matching Windows `SM_CXMINTRACK` floor (~136px).
const MIN_WIN_W: f32 = 144.0;

// Expanded panel width
const EXPANDED_W: f32 = 356.0;

// Quick launch layout
const QL_TILE_SIZE: f32 = 44.0;
const QL_ICON_SIZE: f32 = 28.0;
const QL_COLS: usize = 6;
const QL_MAX_SHORTCUTS: usize = 12;

// Drag activation threshold (prevents clicks from triggering drag-snap)
const DRAG_START_THRESHOLD: f32 = 6.0;

fn font_semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn font_mono_bold() -> FontFamily {
    FontFamily::Name("mono_bold".into())
}

#[derive(Clone, Copy, Debug)]
struct SharedState {
    work_rect: Rect,
    hit_rect: Rect,
    is_open: bool,
    pinned: bool,
    in_settings: bool,
    dragging: bool,
    dismiss_requested: bool,
    want_passthrough: bool,
    needs_passthrough_watch: bool,
    stop: bool,
    last_pill_key: u64,
    perf_mode: bool,
    pill_metrics: PillMetrics,
    auto_hide_fullscreen: bool,
    fullscreen_active: bool,
}

/// In egui 0.31, `request_repaint()` passes `Duration::ZERO`, which sets `outstanding = 1`
/// and forces **two** consecutive frames/GL swaps for every single wake-up.
/// Using a 1ms delay skips the duplicate frame (while still firing immediately once
/// `predicted_dt` is subtracted inside egui), cutting resting idle UI/OpenGL CPU in half.
fn request_single_repaint(ctx: &egui::Context) {
    ctx.request_repaint_after(Duration::from_millis(1));
}

fn compute_sample_mask(is_open: bool, metrics: &PillMetrics) -> u8 {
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

fn effective_pill_metrics(metrics: &PillMetrics, has_battery: bool) -> PillMetrics {
    let mut m = *metrics;
    if !has_battery {
        m.battery = false;
    }
    m.ensure_at_least_one();
    m
}

fn format_rate_compact(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1}M", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.0}K", bps / 1024.0)
    } else {
        format!("{:.0}B", bps)
    }
}

fn format_vram_mb(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.0} MB", mb)
    }
}

fn pill_readout_key(snap: &telemetry::TelemetrySnapshot, metrics: &PillMetrics) -> u64 {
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

enum CachedIcon {
    Loading,
    Loaded(TextureHandle),
    Failed,
}

#[derive(Clone, Debug)]
struct SelfTestState {
    phase: u8, // 0: wait, 1: open, 2: wait open, 3: close via collapse, 4: wait closed, 5: reopen, 6: close via outside dismiss, 7: done
    phase_start: Instant,
}

const SLOT_W_CPU: f32 = 52.0;
const SLOT_W_TEMP: f32 = 56.0;
const SLOT_W_GHZ: f32 = 66.0;
const SLOT_W_RAM: f32 = 58.0;
const SLOT_W_GPU: f32 = 68.0;
const SLOT_W_NET: f32 = 104.0;
const SLOT_W_BAT: f32 = 54.0;

fn collapsed_size(edge: DockEdge, metrics: &PillMetrics, has_battery: bool) -> Vec2 {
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
fn compact_dock_window_rect(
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

fn quick_launch_rows(shortcut_count: usize) -> usize {
    let slots =
        (shortcut_count + usize::from(shortcut_count < QL_MAX_SHORTCUTS)).min(QL_MAX_SHORTCUTS);
    slots.max(1).div_ceil(QL_COLS)
}

fn compute_expanded_height(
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
        let footer_h = 52.0;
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

fn current_process_cpu_us() -> u64 {
    unsafe {
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_ok() {
            let kt = ((k.dwHighDateTime as u64) << 32) | (k.dwLowDateTime as u64);
            let ut = ((u.dwHighDateTime as u64) << 32) | (u.dwLowDateTime as u64);
            (kt + ut) / 10
        } else {
            0
        }
    }
}

struct PerfMonitor {
    enabled: bool,
    window_start: Instant,
    frames: u32,
    update_us_sum: u64,
    update_us_max: u64,
    repaint_calls: u32,
    vp_cmds: u32,
    prev_proc_us: u64,
    prev_ui_us: u64,
    prev_telem_us: u64,
    prev_watcher_us: u64,
    prev_icon_us: u64,
    lines: Vec<String>,
    scenario: Option<String>,
    scenario_start: Instant,
    scenario_phase: u8,
}

impl PerfMonitor {
    fn new(enabled: bool, gl_info: &str, scenario: Option<String>) -> Self {
        let now = Instant::now();
        let mut lines = Vec::new();
        if enabled {
            lines.push(format!(
                "PERF_INIT gl=\"{}\" scenario={:?}",
                gl_info, scenario
            ));
        }
        Self {
            enabled,
            window_start: now,
            frames: 0,
            update_us_sum: 0,
            update_us_max: 0,
            repaint_calls: 0,
            vp_cmds: 0,
            prev_proc_us: current_process_cpu_us(),
            prev_ui_us: current_thread_cpu_us(),
            prev_telem_us: 0,
            prev_watcher_us: 0,
            prev_icon_us: 0,
            lines,
            scenario,
            scenario_start: now,
            scenario_phase: 0,
        }
    }

    fn flush_to_disk(&self) {
        if self.enabled && !self.lines.is_empty() {
            let p = std::env::temp_dir().join("notchelemetry_perf.log");
            let _ = std::fs::write(p, self.lines.join("\n"));
        }
    }
}

fn windows_root_dir() -> std::path::PathBuf {
    std::env::var("SystemRoot")
        .or_else(|_| std::env::var("WINDIR"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from(r"C:\Windows"))
}

/// Neutral built-in Windows apps for `--demo` mode (resolved via `%SystemRoot%`, zero user apps).
fn demo_shortcuts() -> Vec<AppShortcut> {
    let win = windows_root_dir();
    let sys32 = win.join("System32");
    let candidates = [
        ("Notepad", sys32.join("notepad.exe")),
        ("Calculator", sys32.join("calc.exe")),
        ("Paint", sys32.join("mspaint.exe")),
        ("Command Prompt", sys32.join("cmd.exe")),
        ("Task Manager", sys32.join("taskmgr.exe")),
        ("File Explorer", win.join("explorer.exe")),
    ];
    candidates
        .into_iter()
        .filter(|(_, p)| p.exists())
        .map(|(name, p)| AppShortcut {
            name: name.to_owned(),
            path: p.to_string_lossy().into_owned(),
        })
        .collect()
}

/// Clearly synthetic telemetry used ONLY when `--demo-fixed` is passed (for reproducible docs captures).
fn synthetic_demo_telemetry() -> telemetry::TelemetryState {
    let mut history = VecDeque::with_capacity(60);
    for i in 0..60 {
        let t = i as f32 / 59.0;
        let v = 22.0 + 13.0 * (t * TAU * 1.4).sin() + 7.5 * (t * TAU * 3.1 + 0.7).cos() + 5.0 * t;
        history.push_back(v.clamp(8.0, 48.0));
    }
    let latest_cpu = *history.back().unwrap_or(&28.0);
    telemetry::TelemetryState {
        latest: telemetry::TelemetrySnapshot {
            cpu_percent: latest_cpu,
            cpu_mhz: 3850.0,
            temp_c: Some(54.0),
            ram_used_gb: 9.8,
            ram_total_gb: 16.0,
            ram_percent: 61.25,
            disk_free_gb: 184.2,
            disk_total_gb: 512.0,
            disk_used_percent: 64.0,
            net_rx_bps: 4.2 * 1024.0 * 1024.0,
            net_tx_bps: 620.0 * 1024.0,
            uptime_secs: 3 * 3600 + 42 * 60,
            battery: Some(telemetry::BatteryInfo {
                percent: 86,
                charging: true,
            }),
            gpu_percent: Some(34.0),
            gpu_vram_used_mb: Some(2457.6),
            gpu_vram_shared_mb: Some(512.0),
            gpu_temp_c: Some(58.0),
        },
        cpu_history: history,
    }
}

fn main() -> eframe::Result<()> {
    // Optional CLI / env flags for demo mode, docs capture, diagnostics, and CPU benchmarks
    let args: Vec<String> = std::env::args().collect();
    let demo_fixed = args.iter().any(|a| a == "--demo-fixed");
    let demo_mode = demo_fixed
        || args.iter().any(|a| a == "--demo")
        || std::env::var_os("NOTCH_DEMO").is_some();
    let capture_scenario = args
        .iter()
        .find_map(|a| a.strip_prefix("--capture-scenario=").map(str::to_owned));

    if demo_mode || capture_scenario.is_some() {
        let demo_dir = std::env::temp_dir().join("notchelemetry_demo");
        let _ = std::fs::remove_dir_all(&demo_dir);
        set_config_dir_override(demo_dir);
    }

    let mut cfg = if demo_mode || capture_scenario.is_some() {
        AppConfig {
            shortcuts: demo_shortcuts(),
            ..AppConfig::default()
        }
    } else {
        load_config()
    };

    if let Some(ref sc) = capture_scenario {
        match sc.as_str() {
            "pill-top" | "hero-collapsed-top" | "panel-dark" | "settings" | "quicklaunch"
            | "hero-anim" | "drag-guides" | "drag-anim" => {
                cfg.dock_edge = DockEdge::Top;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Dark;
            }
            "pill-bottom" => {
                cfg.dock_edge = DockEdge::Bottom;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Dark;
            }
            "pill-left" => {
                cfg.dock_edge = DockEdge::Left;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Dark;
            }
            "pill-right" => {
                cfg.dock_edge = DockEdge::Right;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Dark;
            }
            "panel-light" => {
                cfg.dock_edge = DockEdge::Top;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Light;
            }
            "panel-custom" => {
                cfg.dock_edge = DockEdge::Top;
                cfg.dock_ratio = 0.5;
                cfg.theme_mode = ThemeMode::Custom;
                cfg.custom_bg = [0x16, 0x15, 0x13];
                cfg.custom_accent = [0xE5, 0xA0, 0x4D];
            }
            _ => {}
        }
    }

    let debug_anim = args.iter().any(|a| a == "--debug-anim")
        || std::env::var_os("NOTCH_DEBUG_ANIM").is_some()
        || std::env::var_os("NOTCH_ANIM_SELFTEST").is_some();
    let perf_enabled =
        args.iter().any(|a| a == "--perf") || std::env::var_os("NOTCH_PERF").is_some();
    let perf_scenario = std::env::var("NOTCH_PERF_SCENARIO").ok();

    let monitors = enumerate_monitors();
    let init_mon = resolve_monitor(&monitors, cfg.monitor_id.as_deref());
    let work = init_mon.work_rect_for_ppp(1.0);
    // Start directly as the exact-size pill (0 transparent margin)
    // so resting CPU is <0.3% and the watcher thread blocks on a Condvar with zero polling.
    let init_col = collapsed_size(cfg.dock_edge, &cfg.pill_metrics, false);
    let init_win = compact_dock_window_rect(work, cfg.dock_edge, cfg.dock_ratio, init_col, 0.0);
    let viewport = egui::ViewportBuilder::default()
        .with_title("NOTCHelemetry")
        .with_position([init_win.left(), init_win.top()])
        .with_inner_size([init_win.width(), init_win.height()])
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false);

    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "NOTCHelemetry",
        options,
        Box::new(move |cc| {
            configure_fonts(&cc.egui_ctx);
            configure_style(&cc.egui_ctx);
            let gl_info = if let Some(gl) = &cc.gl {
                use eframe::glow::HasContext;
                unsafe {
                    let vendor = gl.get_parameter_string(eframe::glow::VENDOR);
                    let renderer = gl.get_parameter_string(eframe::glow::RENDERER);
                    format!("{} | {}", vendor, renderer)
                }
            } else {
                "no-gl".to_owned()
            };
            Ok(Box::new(NotchApp::new(
                cc.egui_ctx.clone(),
                cfg,
                debug_anim,
                perf_enabled,
                &gl_info,
                perf_scenario,
                demo_fixed,
                capture_scenario,
            )))
        }),
    )
}

fn configure_fonts(ctx: &egui::Context) {
    // Start from egui's built-in default_fonts so rendering falls back gracefully if Windows fonts are absent.
    // Proprietary Windows fonts are NEVER bundled; they are loaded at runtime from %SystemRoot%\Fonts.
    let mut fonts = FontDefinitions::default();
    let fonts_dir = windows_root_dir().join("Fonts");

    let mut has_sans = false;
    for name in ["SegUIVar.ttf", "segoeui.ttf"] {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            fonts.font_data.insert(
                "sans_regular".to_owned(),
                FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "sans_regular".to_owned());
            has_sans = true;
            break;
        }
    }

    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    fonts
        .families
        .entry(font_semibold())
        .or_insert_with(|| default_prop.clone());
    for name in ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf"] {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            fonts.font_data.insert(
                "sans_semibold".to_owned(),
                FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(font_semibold())
                .or_default()
                .insert(0, "sans_semibold".to_owned());
            break;
        }
    }

    for name in ["CascadiaMono.ttf", "consola.ttf"] {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            fonts
                .font_data
                .insert("win_mono".to_owned(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "win_mono".to_owned());
            break;
        }
    }

    fonts
        .families
        .entry(font_mono_bold())
        .or_insert_with(|| default_mono.clone());
    for name in ["consolab.ttf", "CascadiaMono.ttf", "seguisb.ttf"] {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            fonts.font_data.insert(
                "win_mono_bold".to_owned(),
                FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(font_mono_bold())
                .or_default()
                .insert(0, "win_mono_bold".to_owned());
            break;
        }
    }

    if has_sans {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("sans_regular".to_owned());
        fonts
            .families
            .entry(font_mono_bold())
            .or_default()
            .push("sans_regular".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = Color32::TRANSPARENT;
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    ctx.set_style(style);
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        lerp(a.r() as f32, b.r() as f32, t).round() as u8,
        lerp(a.g() as f32, b.g() as f32, t).round() as u8,
        lerp(a.b() as f32, b.b() as f32, t).round() as u8,
        lerp(a.a() as f32, b.a() as f32, t).round() as u8,
    )
}

fn with_alpha(c: Color32, factor: f32) -> Color32 {
    let a = ((c.a() as f32) * factor.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn snap_px(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

fn snap_rect(r: Rect, ppp: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(snap_px(r.min.x, ppp), snap_px(r.min.y, ppp)),
        Pos2::new(snap_px(r.max.x, ppp), snap_px(r.max.y, ppp)),
    )
}

fn get_cursor_physical() -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

fn get_cursor_logical(ppp: f32) -> Option<Pos2> {
    let (x, y) = get_cursor_physical()?;
    Some(Pos2::new(x as f32 / ppp, y as f32 / ppp))
}

fn first_letter(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('A')
        .to_uppercase()
        .to_string()
}

fn edge_inward_dir(edge: DockEdge) -> Vec2 {
    match edge {
        DockEdge::Top => Vec2::new(0.0, 1.0),
        DockEdge::Bottom => Vec2::new(0.0, -1.0),
        DockEdge::Left => Vec2::new(1.0, 0.0),
        DockEdge::Right => Vec2::new(-1.0, 0.0),
    }
}

fn pill_alpha_for_t(t: f32) -> f32 {
    1.0 - smoothstep(0.00, 0.35, t)
}

fn dashboard_alpha_for_t(t: f32) -> f32 {
    smoothstep(0.15, 0.70, t)
}

/// Cached pre-shaped text galleys for the collapsed pill so idle frames do ZERO font shaping.
#[derive(Default)]
struct PillGalleyCache {
    key: String,
    horiz_pairs: Vec<(Arc<Galley>, Option<Arc<Galley>>, f32)>,
    vert_pairs: Vec<(Arc<Galley>, Arc<Galley>)>,
}

fn drag_overlay_id() -> ViewportId {
    ViewportId::from_hash_of("notch_drag_overlay")
}

/// Snapshot of one frame rendered inside the pre-sized full-screen drag overlay viewport.
/// All positions are in logical virtual-screen coordinates; the overlay subtracts `work.min`.
#[derive(Clone)]
struct DragOverlayFrame {
    work: Rect,
    blob_screen: Rect,
    shell_screen_pts: Vec<Pos2>,
    anchor_edge: Option<DockEdge>,
    corner_r: f32,
    active_snap: Option<MagneticSnap>,
    ghost_screen: Option<Rect>,
    cursor_outside_work: Option<Pos2>,
    readout: String,
    show_drag_guides: bool,
    drag_guide_alpha: f32,
    guide_intensity: GuideIntensity,
    win_anim_enabled: bool,
    elapsed_total: f32,
    pal: Palette,
    border_col: Color32,
    dot_color: Color32,
    pill_alpha: f32,
    active_edge: DockEdge,
    fixed_pill_screen: Rect,
    snap: telemetry::TelemetrySnapshot,
    pill_metrics: PillMetrics,
    ripples: Vec<Ripple>,
    neck_screen_poly: Option<Vec<Pos2>>,
    dragging_free: bool,
}

#[derive(Default)]
struct DragOverlayShared {
    frame: Option<DragOverlayFrame>,
    pill_cache: PillGalleyCache,
}

/// Cached CPU chart spline, gradient fill mesh, and peak badge (rebuilt strictly at 1 Hz or on theme/rect change).
struct ChartCache {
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

struct NotchApp {
    telemetry: TelemetryService,
    cached_telemetry: telemetry::TelemetryState,
    cached_telem_version: u64,
    icon_loader: IconLoader,
    icon_cache: HashMap<String, CachedIcon>,
    cfg: AppConfig,

    // Spring physics core (all state transitions change TARGETS only)
    pos_spring: Spring2D,
    w_spring: Spring,
    h_spring: Spring,
    r_spring: Spring,
    open_spring: Spring,
    scale_spring: Spring2D,
    hover_lean: Spring2D,
    blob: GooeyBlob,
    ripples: Vec<Ripple>,

    // Interaction & state machine
    target_open: bool,
    pinned_open: bool,
    show_settings: bool,
    dialog_open: bool,
    quit_after_close: bool,
    dragging_free: bool,
    drag_grab_offset: Vec2,
    drag_pending_after_collapse: bool,
    landing_pending: bool,
    press_down_on_blob: bool,
    was_hovered: bool,
    active_snap: Option<MagneticSnap>,
    prev_dock_before_drag: (DockEdge, f32),
    prev_monitor_before_drag: String,
    prev_snapped_center: bool,
    drag_guide_alpha: f32,
    drag_ghost_rect: Option<Rect>,
    cursor_outside_work: Option<Pos2>,
    last_drag_readout: String,
    last_pill_click: Option<Instant>,
    monitors: Vec<MonitorInfo>,
    active_monitor_id: String,
    last_ppp: f32,
    display_watcher: DisplayChangeWatcher,
    hidden_for_fullscreen: bool,
    overlay_shared: Arc<Mutex<DragOverlayShared>>,
    overlay_painted: Arc<AtomicBool>,
    overlay_rect: Rect,
    overlay_shown: bool,
    overlay_wait_frames: u8,
    root_hidden_for_overlay: bool,
    root_handoff_frames: u8,
    last_work_rect: Rect,
    last_work_check: Instant,
    win_rect: Rect,
    compact_shrink_at: Option<Instant>,
    passthrough_applied: bool,
    pill_cache: PillGalleyCache,
    chart_cache: ChartCache,

    // Timing & Windows Reduce Motion preference (used solely to shorten/skip open/close & drag animations)
    start_instant: Instant,
    last_frame: Instant,
    was_animating: bool,
    win_anim_enabled: bool,

    // OS toggles & background threads
    startup_enabled: bool,
    desktop_icon_enabled: bool,
    watcher_cpu_us: Arc<AtomicU64>,
    anim_active: Arc<AtomicBool>,
    shared: Arc<(Mutex<SharedState>, Condvar)>,

    // Diagnostics (--debug-anim / --perf / self-test / --demo-fixed / --capture-scenario)
    debug_anim: bool,
    close_session_start: Option<Instant>,
    close_update_counter: usize,
    debug_log_lines: Vec<String>,
    selftest: Option<SelfTestState>,
    perf: PerfMonitor,
    demo_fixed: bool,
    capture_scenario: Option<String>,
    capture_phase: u8,
    capture_start: Instant,
    capture_rect_written: bool,
}

impl Drop for NotchApp {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.stop = true;
            cvar.notify_all();
        }
        if self.debug_anim && !self.debug_log_lines.is_empty() {
            let log_path = std::env::temp_dir().join("notchelemetry_debug_anim.log");
            let _ = std::fs::write(&log_path, self.debug_log_lines.join("\n"));
        }
        self.perf.flush_to_disk();
    }
}

impl NotchApp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        ctx: egui::Context,
        cfg: AppConfig,
        debug_anim: bool,
        perf_enabled: bool,
        gl_info: &str,
        perf_scenario: Option<String>,
        demo_fixed: bool,
        capture_scenario: Option<String>,
    ) -> Self {
        let monitors = enumerate_monitors();
        let init_mon = resolve_monitor(&monitors, cfg.monitor_id.as_deref()).clone();
        let work = init_mon.work_rect_for_ppp(1.0);
        let col_sz = collapsed_size(cfg.dock_edge, &cfg.pill_metrics, false);
        let init_win = compact_dock_window_rect(work, cfg.dock_edge, cfg.dock_ratio, col_sz, 0.0);
        let init_slot = docked_slot_rect(work, cfg.dock_edge, cfg.dock_ratio, col_sz);
        let init_screen_hit = init_slot.expand(6.0);

        let watcher_cpu_us = Arc::new(AtomicU64::new(0));
        let anim_active = Arc::new(AtomicBool::new(false));
        let shared = Arc::new((
            Mutex::new(SharedState {
                work_rect: work,
                hit_rect: init_screen_hit,
                is_open: false,
                pinned: false,
                in_settings: false,
                dragging: false,
                dismiss_requested: false,
                want_passthrough: false,
                needs_passthrough_watch: false,
                stop: false,
                last_pill_key: 0,
                perf_mode: perf_enabled,
                pill_metrics: cfg.pill_metrics,
                auto_hide_fullscreen: cfg.auto_hide_fullscreen,
                fullscreen_active: false,
            }),
            Condvar::new(),
        ));

        let wake_ctx = ctx.clone();
        let telem_shared = shared.clone();
        let initial_mask = compute_sample_mask(false, &cfg.pill_metrics);
        let telemetry = TelemetryService::spawn(initial_mask, move |snap| {
            let mut should_wake = true;
            if let Ok(mut st) = telem_shared.0.lock() {
                // Lightweight 1 Hz fullscreen check (~2us) on the existing telemetry thread
                if st.auto_hide_fullscreen && !st.dragging && !st.in_settings {
                    let fs = is_fullscreen_active();
                    if fs != st.fullscreen_active {
                        st.fullscreen_active = fs;
                        st.last_pill_key = pill_readout_key(snap, &st.pill_metrics);
                        drop(st);
                        request_single_repaint(&wake_ctx);
                        return;
                    }
                }
                if st.fullscreen_active {
                    should_wake = st.perf_mode;
                } else if st.is_open || st.dragging {
                    should_wake = true;
                } else {
                    // When collapsed, wake UI ONLY if an enabled pill metric actually changed
                    // (or in --perf mode once per second so the perf logger ticks cleanly).
                    let new_key = pill_readout_key(snap, &st.pill_metrics);
                    if new_key != st.last_pill_key {
                        st.last_pill_key = new_key;
                        should_wake = true;
                    } else {
                        should_wake = st.perf_mode;
                    }
                }
            }
            if should_wake {
                request_single_repaint(&wake_ctx);
            }
        });
        let initial_state = if demo_fixed {
            synthetic_demo_telemetry()
        } else {
            telemetry.snapshot()
        };
        let cached_telem_version = telemetry.version.load(Ordering::Relaxed);
        if let Ok(mut st) = shared.0.lock() {
            st.last_pill_key = pill_readout_key(&initial_state.latest, &cfg.pill_metrics);
        }

        let dw_ctx = ctx.clone();
        let display_watcher = DisplayChangeWatcher::spawn(move || {
            request_single_repaint(&dw_ctx);
        });

        let icon_ctx = ctx.clone();
        let icon_loader = IconLoader::spawn(move || {
            icon_ctx.request_repaint();
        });

        // Dedicated Condvar-blocking watcher + 60Hz unfocused animation pump:
        // Completely blocks on Condvar (0% CPU, 0 polling) whenever collapsed & settled!
        let wcpu_ref = watcher_cpu_us.clone();
        let anim_flag = anim_active.clone();
        let shared_ref = shared.clone();
        std::thread::spawn(move || {
            let (lock, cvar) = &*shared_ref;
            let mut prev_lbtn = false;
            let mut guard = lock.lock().unwrap();
            while !guard.stop {
                let is_anim = anim_flag.load(Ordering::Relaxed);
                let need_watch =
                    is_anim || guard.is_open || guard.dragging || guard.needs_passthrough_watch;
                if !need_watch {
                    prev_lbtn = false;
                    wcpu_ref.store(current_thread_cpu_us(), Ordering::Relaxed);
                    guard = cvar.wait(guard).unwrap();
                    continue;
                }

                let st = *guard;
                drop(guard);

                let ppp = ctx.pixels_per_point().max(1.0);
                let cur = if st.needs_passthrough_watch
                    || (st.is_open && !st.pinned && !st.dragging && !st.in_settings)
                {
                    get_cursor_logical(ppp)
                } else {
                    None
                };

                let mut need_wake = is_anim && !st.dragging;
                let next_passthrough = if st.needs_passthrough_watch {
                    if st.dragging || st.in_settings {
                        false
                    } else if let Some(c) = cur {
                        !st.hit_rect.contains(c)
                    } else {
                        !st.is_open
                    }
                } else {
                    false
                };

                let mut dismiss = false;
                if st.is_open && !st.pinned && !st.dragging && !st.in_settings {
                    let lbtn =
                        unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
                    if lbtn && !prev_lbtn {
                        if let Some(c) = cur {
                            if !st.hit_rect.contains(c) {
                                dismiss = true;
                                need_wake = true;
                            }
                        }
                    }
                    prev_lbtn = lbtn;
                } else {
                    prev_lbtn = false;
                }

                guard = lock.lock().unwrap();
                if next_passthrough != guard.want_passthrough {
                    guard.want_passthrough = next_passthrough;
                    need_wake = true;
                }
                if dismiss {
                    guard.dismiss_requested = true;
                }
                if guard.stop {
                    break;
                }

                if need_wake {
                    ctx.request_repaint();
                }

                wcpu_ref.store(current_thread_cpu_us(), Ordering::Relaxed);

                // Cap animation pump at 60Hz (16ms), full-screen drag at ~33Hz (30ms -> <5% CPU),
                // and outside-click/passthrough poll at 60ms max
                let sleep_ms = if st.dragging {
                    30
                } else if is_anim {
                    16
                } else {
                    60
                };
                let (next_g, _) = cvar
                    .wait_timeout(guard, Duration::from_millis(sleep_ms))
                    .unwrap();
                guard = next_g;
            }
        });

        let now = Instant::now();
        let selftest_on = std::env::var_os("NOTCH_ANIM_SELFTEST").is_some();
        let win_anim_enabled = is_windows_animation_enabled();
        let prev_dock_before_drag = (cfg.dock_edge, cfg.dock_ratio);

        Self {
            telemetry,
            cached_telemetry: initial_state,
            cached_telem_version,
            icon_loader,
            icon_cache: HashMap::new(),
            cfg,
            pos_spring: Spring2D::with_ratio(init_slot.center(), 260.0, 0.56),
            w_spring: Spring::with_ratio(col_sz.x, 300.0, 0.52),
            h_spring: Spring::with_ratio(col_sz.y, 225.0, 0.54),
            r_spring: Spring::with_ratio(16.0, 240.0, 0.56),
            open_spring: Spring::with_ratio(0.0, 240.0, 0.68),
            scale_spring: Spring2D::with_ratio(Pos2::new(1.0, 1.0), 420.0, 0.52),
            hover_lean: Spring2D::with_ratio(Pos2::ZERO, 180.0, 0.72),
            blob: GooeyBlob::new(),
            ripples: Vec::new(),
            target_open: false,
            pinned_open: false,
            show_settings: false,
            dialog_open: false,
            quit_after_close: false,
            dragging_free: false,
            drag_grab_offset: Vec2::ZERO,
            drag_pending_after_collapse: false,
            landing_pending: false,
            press_down_on_blob: false,
            was_hovered: false,
            active_snap: None,
            prev_dock_before_drag,
            prev_monitor_before_drag: init_mon.id.clone(),
            prev_snapped_center: false,
            drag_guide_alpha: 0.0,
            drag_ghost_rect: None,
            cursor_outside_work: None,
            last_drag_readout: String::new(),
            last_pill_click: None,
            monitors,
            active_monitor_id: init_mon.id,
            last_ppp: 1.0,
            display_watcher,
            hidden_for_fullscreen: false,
            overlay_shared: Arc::new(Mutex::new(DragOverlayShared::default())),
            overlay_painted: Arc::new(AtomicBool::new(false)),
            overlay_rect: work,
            overlay_shown: false,
            overlay_wait_frames: 0,
            root_hidden_for_overlay: false,
            root_handoff_frames: 0,
            last_work_rect: work,
            last_work_check: now - Duration::from_secs(5),
            win_rect: init_win,
            compact_shrink_at: None,
            passthrough_applied: false,
            pill_cache: PillGalleyCache::default(),
            chart_cache: ChartCache::default(),
            start_instant: now,
            last_frame: now,
            was_animating: false,
            win_anim_enabled,
            startup_enabled: is_startup_enabled(),
            desktop_icon_enabled: is_desktop_shortcut_present(),
            watcher_cpu_us,
            anim_active,
            shared,
            debug_anim,
            close_session_start: None,
            close_update_counter: 0,
            debug_log_lines: Vec::new(),
            selftest: if selftest_on {
                Some(SelfTestState {
                    phase: 0,
                    phase_start: now,
                })
            } else {
                None
            },
            perf: PerfMonitor::new(perf_enabled, gl_info, perf_scenario),
            demo_fixed,
            capture_scenario,
            capture_phase: 0,
            capture_start: now,
            capture_rect_written: false,
        }
    }

    fn wake_watcher(&self) {
        self.shared.1.notify_one();
    }

    fn current_collapsed_size(&self, edge: DockEdge) -> Vec2 {
        collapsed_size(
            edge,
            &self.cfg.pill_metrics,
            self.cached_telemetry.latest.battery.is_some(),
        )
    }

    fn active_monitor(&self) -> &MonitorInfo {
        resolve_monitor(&self.monitors, Some(&self.active_monitor_id))
    }

    fn move_to_monitor(&mut self, ctx: &egui::Context, mon_id: String, is_primary: bool) {
        self.monitors = enumerate_monitors();
        let target_mon = resolve_monitor(&self.monitors, Some(&mon_id)).clone();
        let ppp = ctx.pixels_per_point().max(1.0);
        let work = target_mon.work_rect_for_ppp(ppp);
        self.active_monitor_id = target_mon.id.clone();
        self.cfg.monitor_id = if is_primary || target_mon.is_primary {
            None
        } else {
            Some(target_mon.id)
        };
        self.last_work_rect = work;
        save_config(&self.cfg);

        let sz = if self.target_open {
            self.current_expanded_size()
        } else {
            self.current_collapsed_size(self.cfg.dock_edge)
        };
        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz);
        let margin = if self.target_open { 44.0 } else { 0.0 };
        let need_win =
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz, margin);
        self.apply_window_rect(ctx, need_win);
        self.pos_spring.snap_to(slot.center());
        self.w_spring.snap_to(sz.x);
        self.h_spring.snap_to(sz.y);
        self.compact_shrink_at = None;
        ctx.request_repaint();
    }

    fn reset_position_to_top_center(&mut self, ctx: &egui::Context, _work: Rect) {
        self.monitors = enumerate_monitors();
        let primary = primary_monitor(&self.monitors).clone();
        let ppp = ctx.pixels_per_point().max(1.0);
        let work = primary.work_rect_for_ppp(ppp);
        let changing_monitor = self.active_monitor_id != primary.id;

        self.dragging_free = false;
        self.drag_pending_after_collapse = false;
        self.active_snap = None;
        self.cursor_outside_work = None;
        self.active_monitor_id = primary.id;
        self.cfg.monitor_id = None;
        self.cfg.dock_edge = DockEdge::Top;
        self.cfg.dock_ratio = 0.5;
        self.last_work_rect = work;
        save_config(&self.cfg);

        if self.target_open {
            let exp_sz = self.current_expanded_size();
            let slot = docked_slot_rect(work, DockEdge::Top, 0.5, exp_sz);
            let need_win = compact_dock_window_rect(work, DockEdge::Top, 0.5, exp_sz, 44.0);
            self.apply_window_rect(ctx, need_win);
            if changing_monitor {
                self.pos_spring.snap_to(slot.center());
            } else {
                self.pos_spring.set_params_ratio(220.0, 0.56);
                self.pos_spring.set_target(slot.center());
            }
            self.w_spring.target = exp_sz.x;
            self.h_spring.target = exp_sz.y;
        } else {
            let col_sz = self.current_collapsed_size(DockEdge::Top);
            let slot = docked_slot_rect(work, DockEdge::Top, 0.5, col_sz);
            if changing_monitor {
                let need_win = compact_dock_window_rect(work, DockEdge::Top, 0.5, col_sz, 0.0);
                self.apply_window_rect(ctx, need_win);
                self.pos_spring.snap_to(slot.center());
                self.w_spring.snap_to(col_sz.x);
                self.h_spring.snap_to(col_sz.y);
            } else {
                // Smooth glide across screen to Top-center inside the pre-sized drag overlay
                // (keeps the main compact pill window from resizing to full-screen).
                self.pos_spring.set_params_ratio(220.0, 0.54);
                self.w_spring.set_params_ratio(260.0, 0.56);
                self.h_spring.set_params_ratio(260.0, 0.56);
                self.pos_spring.set_target(slot.center());
                self.w_spring.target = col_sz.x;
                self.h_spring.target = col_sz.y;
                self.landing_pending = true;
            }
            self.r_spring.target = 16.0;
            self.compact_shrink_at = None;
        }
        if self.cfg.physics_enabled {
            self.blob.poke_dir(Vec2::new(0.0, 1.0), 110.0);
        }
        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    fn current_expanded_size(&self) -> Vec2 {
        let s = &self.cached_telemetry.latest;
        let has_bat = s.battery.is_some();
        let has_gpu =
            s.gpu_percent.is_some() || s.gpu_vram_used_mb.is_some() || s.gpu_temp_c.is_some();
        let mut h = compute_expanded_height(
            self.show_settings,
            self.cfg.theme_mode == ThemeMode::Custom,
            has_gpu,
            has_bat,
            self.cfg.shortcuts.len(),
        );
        if self.show_settings {
            let max_h = (self.last_work_rect.height() - 16.0).max(360.0);
            h = h.min(max_h);
        }
        Vec2::new(EXPANDED_W, h)
    }

    /// Unified animated open path (only sets spring TARGETS — never snaps unless Windows Reduce Motion is on).
    fn request_open(&mut self, ctx: &egui::Context, work: Rect) {
        self.target_open = true;
        self.quit_after_close = false;
        self.close_session_start = None;
        self.compact_shrink_at = None;

        let exp_sz = self.current_expanded_size();
        // Ensure OS window covers the expanded panel + overshoot margin before spring launches
        let need_win =
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz, 44.0);
        self.apply_window_rect(ctx, need_win);

        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz);

        if !self.win_anim_enabled {
            // Windows Reduce Motion: shorten/skip spring bounce
            self.w_spring.set_params_ratio(1400.0, 1.0);
            self.h_spring.set_params_ratio(1400.0, 1.0);
            self.r_spring.set_params_ratio(1400.0, 1.0);
            self.pos_spring.set_params_ratio(1400.0, 1.0);
            self.open_spring.set_params_ratio(1400.0, 1.0);
        } else if self.cfg.physics_enabled {
            // Different axis stiffness so leading axis spreads first, other lags & overshoots (~12-15%)
            match self.cfg.dock_edge {
                DockEdge::Top | DockEdge::Bottom => {
                    self.w_spring.set_params_ratio(310.0, 0.52);
                    self.h_spring.set_params_ratio(225.0, 0.56);
                }
                DockEdge::Left | DockEdge::Right => {
                    self.h_spring.set_params_ratio(310.0, 0.52);
                    self.w_spring.set_params_ratio(225.0, 0.56);
                }
            }
            self.r_spring.set_params_ratio(240.0, 0.58);
            self.pos_spring.set_params_ratio(255.0, 0.58);
            self.open_spring.set_params_ratio(240.0, 0.70);
            self.blob
                .poke_dir(edge_inward_dir(self.cfg.dock_edge), 125.0);
        } else {
            self.w_spring.set_params_ratio(280.0, 0.94);
            self.h_spring.set_params_ratio(280.0, 0.94);
            self.r_spring.set_params_ratio(280.0, 0.94);
            self.pos_spring.set_params_ratio(280.0, 0.94);
            self.open_spring.set_params_ratio(280.0, 0.94);
        }

        self.w_spring.target = exp_sz.x;
        self.h_spring.target = exp_sz.y;
        self.r_spring.target = 20.0;
        self.pos_spring.set_target(slot.center());
        self.open_spring.target = 1.0;

        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    /// ONE unified animated close path for ALL close triggers (pill/header click, collapse chevron,
    /// close X, outside-click dismiss, and drag-while-expanded).
    fn request_close(&mut self, ctx: &egui::Context, work: Rect, reason: &str) {
        if !self.target_open && self.open_spring.target <= 0.001 {
            return;
        }
        self.target_open = false;
        self.pinned_open = false;

        let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
        let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);

        if !self.win_anim_enabled {
            // Windows Reduce Motion: shorten/skip spring bounce
            self.w_spring.set_params_ratio(1400.0, 1.0);
            self.h_spring.set_params_ratio(1400.0, 1.0);
            self.r_spring.set_params_ratio(1400.0, 1.0);
            self.pos_spring.set_params_ratio(1400.0, 1.0);
            self.open_spring.set_params_ratio(1400.0, 1.0);
        } else if self.cfg.physics_enabled {
            // Quick gulp: stiffer & nicely damped (~2-4% overshoot so height dips softly to ~23px, never negative!)
            match self.cfg.dock_edge {
                DockEdge::Top | DockEdge::Bottom => {
                    self.h_spring.set_params_ratio(320.0, 0.78);
                    self.w_spring.set_params_ratio(270.0, 0.68);
                }
                DockEdge::Left | DockEdge::Right => {
                    self.w_spring.set_params_ratio(320.0, 0.78);
                    self.h_spring.set_params_ratio(270.0, 0.68);
                }
            }
            self.r_spring.set_params_ratio(300.0, 0.74);
            self.pos_spring.set_params_ratio(300.0, 0.76);
            self.open_spring.set_params_ratio(300.0, 0.80);
            self.blob
                .poke_dir(-edge_inward_dir(self.cfg.dock_edge), 95.0);
        } else {
            self.w_spring.set_params_ratio(320.0, 0.94);
            self.h_spring.set_params_ratio(320.0, 0.94);
            self.r_spring.set_params_ratio(320.0, 0.94);
            self.pos_spring.set_params_ratio(320.0, 0.94);
            self.open_spring.set_params_ratio(320.0, 0.94);
        }

        self.w_spring.target = col_sz.x;
        self.h_spring.target = col_sz.y;
        self.r_spring.target = 16.0;
        self.pos_spring.set_target(slot.center());
        self.open_spring.target = 0.0;

        if self.debug_anim {
            self.close_session_start = Some(Instant::now());
            self.close_update_counter = 0;
            self.debug_log_lines.push(format!(
                "CLOSE_START reason={} open={:.4} w={:.1} h={:.1}",
                reason, self.open_spring.pos, self.w_spring.pos, self.h_spring.pos
            ));
        }

        self.anim_active.store(true, Ordering::Relaxed);
        self.wake_watcher();
        ctx.request_repaint();
    }

    fn apply_window_rect(&mut self, ctx: &egui::Context, target: Rect) {
        let pos_changed = (self.win_rect.left() - target.left()).abs() > 0.5
            || (self.win_rect.top() - target.top()).abs() > 0.5;
        let size_changed = (self.win_rect.width() - target.width()).abs() > 0.5
            || (self.win_rect.height() - target.height()).abs() > 0.5;
        if pos_changed {
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target.min));
        }
        if size_changed {
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(target.size()));
        }
        if pos_changed || size_changed {
            self.win_rect = target;
        }
    }

    fn poll_loaded_icons(&mut self, ctx: &egui::Context) {
        for (path, maybe_icon) in self.icon_loader.poll() {
            if let Some(img) = maybe_icon {
                let color_image = ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.rgba,
                );
                let handle = ctx.load_texture(
                    format!("ql_icon_{}", path),
                    color_image,
                    TextureOptions::LINEAR,
                );
                self.icon_cache.insert(path, CachedIcon::Loaded(handle));
            } else {
                self.icon_cache.insert(path, CachedIcon::Failed);
            }
        }
    }

    /// Synchronize OS window size cleanly:
    /// - Full primary work area while free-dragging, landing glide, or guide fade-out (unclipped drag + guides!)
    /// - Compact expanded bounds while open/animating (zero resize during close!)
    /// - Exact pill bounds while resting collapsed (0 margin when IdleMotion::Off -> Condvar-sleeping watcher!)
    fn sync_overlay_window(&mut self, ctx: &egui::Context, ppp: f32, now: Instant) -> Rect {
        let display_changed = self.display_watcher.take_changed();
        let ppp_changed = (ppp - self.last_ppp).abs() > 0.01;
        // DisplayChangeWatcher handles WM_DISPLAYCHANGE / SPI_SETWORKAREA immediately;
        // keep only a low-frequency 30s fallback poll to avoid unnecessary monitor enumeration.
        let periodic = now.duration_since(self.last_work_check) >= Duration::from_secs(30);

        if display_changed || ppp_changed || periodic {
            self.last_work_check = now;
            self.last_ppp = ppp;
            self.monitors = enumerate_monitors();
            if !self.dragging_free {
                let desired_id = self.cfg.monitor_id.as_deref();
                let resolved = resolve_monitor(&self.monitors, desired_id);
                if resolved.id != self.active_monitor_id {
                    self.active_monitor_id = resolved.id.clone();
                }
            }
        }

        let work = self.active_monitor().work_rect_for_ppp(ppp);
        let work_changed = (self.last_work_rect.left() - work.left()).abs() > 1.0
            || (self.last_work_rect.top() - work.top()).abs() > 1.0
            || (self.last_work_rect.width() - work.width()).abs() > 1.0
            || (self.last_work_rect.height() - work.height()).abs() > 1.0;

        if work_changed || ppp_changed || display_changed {
            self.last_work_rect = work;
            if !self.dragging_free {
                let sz = if self.target_open {
                    self.current_expanded_size()
                } else {
                    self.current_collapsed_size(self.cfg.dock_edge)
                };
                let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, sz);
                if ppp_changed
                    || display_changed
                    || self.start_instant.elapsed() < Duration::from_millis(250)
                {
                    self.pos_spring.snap_to(slot.center());
                } else {
                    self.pos_spring.set_target(slot.center());
                }
            }
        }

        if self.hidden_for_fullscreen {
            return work;
        }

        let desired_win = if self.dragging_free
            || self.landing_pending
            || self.drag_guide_alpha > 0.005
        {
            // Keep the main compact window untouched while the separate pre-sized
            // drag overlay viewport handles full-screen drag & guide rendering.
            self.win_rect
        } else if self.target_open {
            let exp_sz = self.current_expanded_size();
            compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz, 44.0)
        } else if self.all_springs_settled() {
            let shrink_ready = self.root_hidden_for_overlay
                || self.compact_shrink_at.map(|t| now >= t).unwrap_or(true);
            if shrink_ready {
                self.compact_shrink_at = None;
                let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
                compact_dock_window_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz, 0.0)
            } else {
                self.win_rect
            }
        } else {
            self.win_rect
        };

        self.apply_window_rect(ctx, desired_win);
        work
    }

    fn all_springs_settled(&self) -> bool {
        self.pos_spring.is_settled()
            && self.w_spring.is_settled()
            && self.h_spring.is_settled()
            && self.r_spring.is_settled()
            && self.open_spring.is_settled()
            && self.scale_spring.is_settled()
            && self.hover_lean.is_settled()
            && self.blob.is_settled()
            && self.ripples.is_empty()
    }

    fn settle_all_if_close(&mut self) -> bool {
        let s1 = self.pos_spring.settle_if_close();
        let s2 = self.w_spring.settle_if_close();
        let s3 = self.h_spring.settle_if_close();
        let s4 = self.r_spring.settle_if_close();
        let s5 = self.open_spring.settle_if_close();
        let s6 = self.scale_spring.settle_if_close();
        let s7 = self.hover_lean.settle_if_close();
        let s8 = self.blob.settle_if_close();
        s1 && s2 && s3 && s4 && s5 && s6 && s7 && s8 && self.ripples.is_empty()
    }
}

fn format_uptime(secs: u64) -> String {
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

fn format_rate(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

fn temp_status(temp: Option<f32>, pal: &Palette) -> (&'static str, Color32) {
    match temp {
        Some(t) if t >= 85.0 => ("Throttling risk", pal.semantic_crit),
        Some(t) if t >= 72.0 => ("Warm", pal.semantic_warn),
        Some(_) => ("Normal", pal.semantic_ok),
        None => ("No sensor", pal.text_muted),
    }
}

fn ram_color(pct: f32, pal: &Palette) -> Color32 {
    if pct >= 88.0 {
        pal.semantic_crit
    } else if pct >= 75.0 {
        pal.semantic_warn
    } else {
        pal.accent
    }
}

fn disk_color(pct: f32, pal: &Palette) -> Color32 {
    if pct >= 90.0 {
        pal.semantic_crit
    } else if pct >= 80.0 {
        pal.semantic_warn
    } else {
        pal.semantic_ok
    }
}

impl eframe::App for NotchApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let update_t0 = Instant::now();
        self.poll_loaded_icons(ctx);

        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        // First frame after sleep uses 1/120s so springs never jump on wake; clamp <= 50ms
        let dt = if self.was_animating {
            raw_dt.clamp(0.0, MAX_FRAME_DT)
        } else {
            1.0 / 120.0
        };

        let ppp = ctx.pixels_per_point().max(1.0);
        let mut work = self.sync_overlay_window(ctx, ppp, now);

        // Automated acceptance self-test (only when NOTCH_ANIM_SELFTEST=1)
        if let Some(mut st) = self.selftest.take() {
            match st.phase {
                0 => {
                    if st.phase_start.elapsed() >= Duration::from_millis(200) {
                        st.phase = 1;
                        st.phase_start = now;
                        self.request_open(ctx, work);
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                1 => {
                    if self.all_springs_settled() && self.target_open {
                        st.phase = 2;
                        st.phase_start = now;
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                2 => {
                    if st.phase_start.elapsed() >= Duration::from_millis(160) {
                        st.phase = 3;
                        st.phase_start = now;
                        self.request_close(ctx, work, "pill_header_click");
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                3 => {
                    if self.all_springs_settled() && !self.target_open {
                        st.phase = 4;
                        st.phase_start = now;
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                4 => {
                    if st.phase_start.elapsed() >= Duration::from_millis(160) {
                        st.phase = 5;
                        st.phase_start = now;
                        self.request_open(ctx, work);
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                5 => {
                    if self.all_springs_settled() && self.target_open {
                        st.phase = 6;
                        st.phase_start = now;
                        self.request_close(ctx, work, "outside_dismiss");
                    }
                }
                6 if self.all_springs_settled() && !self.target_open => {
                    st.phase = 7;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                _ => {}
            }
            self.selftest = Some(st);
        }

        // Pull watcher state (outside-click dismiss, click-through flag, fullscreen state)
        let mut desired_passthrough = self.passthrough_applied;
        let mut trigger_dismiss = false;
        let mut fullscreen_active = false;
        if let Ok(mut st) = self.shared.0.lock() {
            desired_passthrough = st.want_passthrough;
            fullscreen_active = st.fullscreen_active;
            if st.dismiss_requested {
                st.dismiss_requested = false;
                if !self.pinned_open && !self.show_settings && !self.dialog_open {
                    trigger_dismiss = true;
                }
            }
        }
        let want_hidden = self.cfg.auto_hide_fullscreen
            && fullscreen_active
            && !self.dragging_free
            && !self.overlay_shown
            && !self.root_hidden_for_overlay
            && !self.show_settings
            && !self.dialog_open
            && self.capture_scenario.is_none();
        if want_hidden != self.hidden_for_fullscreen {
            self.hidden_for_fullscreen = want_hidden;
            if want_hidden {
                if self.target_open {
                    self.target_open = false;
                    self.pinned_open = false;
                    let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
                    let slot =
                        docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);
                    self.w_spring.snap_to(col_sz.x);
                    self.h_spring.snap_to(col_sz.y);
                    self.pos_spring.snap_to(slot.center());
                    self.open_spring.snap_to(0.0);
                    self.r_spring.snap_to(16.0);
                }
                self.anim_active.store(false, Ordering::Relaxed);
                self.telemetry.set_sample_mask(0);
                self.perf.vp_cmds += 1;
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                return;
            } else {
                self.perf.vp_cmds += 2;
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                work = self.sync_overlay_window(ctx, ppp, now);
                ctx.request_repaint();
            }
        } else if self.hidden_for_fullscreen {
            self.anim_active.store(false, Ordering::Relaxed);
            return;
        }
        if trigger_dismiss {
            self.request_close(ctx, work, "outside_click");
        }

        // Refresh telemetry snapshot ONLY when a new 1 Hz sample arrived (skipped in --demo-fixed synthetic mode)
        let fast_anim = !self.w_spring.is_settled() || !self.h_spring.is_settled();
        let telem_ver = self.telemetry.version.load(Ordering::Relaxed);
        if !self.demo_fixed && !fast_anim && telem_ver != self.cached_telem_version {
            if let Some(fresh) = self.telemetry.try_snapshot() {
                self.cached_telem_version = telem_ver;
                self.cached_telemetry = fresh;
            }
        }

        let snap = self.cached_telemetry.latest.clone();
        let pal = Palette::from_config(&self.cfg);
        let horiz_pill = self.current_collapsed_size(DockEdge::Top);
        let vert_pill = self.current_collapsed_size(DockEdge::Left);

        // Keep target size synchronized if Settings / Custom / GPU / Battery / QL / Pill metrics change
        if self.target_open && !self.dragging_free {
            let exp_sz = self.current_expanded_size();
            let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, exp_sz);
            if (self.h_spring.target - exp_sz.y).abs() > 0.5
                || (self.w_spring.target - exp_sz.x).abs() > 0.5
            {
                self.w_spring.target = exp_sz.x;
                self.h_spring.target = exp_sz.y;
                self.pos_spring.set_target(slot.center());
            }
        } else if !self.target_open && !self.dragging_free && !self.landing_pending {
            let col_sz = self.current_collapsed_size(self.cfg.dock_edge);
            let slot = docked_slot_rect(work, self.cfg.dock_edge, self.cfg.dock_ratio, col_sz);
            if (self.h_spring.target - col_sz.y).abs() > 0.5
                || (self.w_spring.target - col_sz.x).abs() > 0.5
            {
                self.w_spring.target = col_sz.x;
                self.h_spring.target = col_sz.y;
                self.pos_spring.set_target(slot.center());
                let need_win = compact_dock_window_rect(
                    work,
                    self.cfg.dock_edge,
                    self.cfg.dock_ratio,
                    col_sz,
                    0.0,
                );
                self.apply_window_rect(ctx, need_win);
            }
        }

        // If user started dragging while expanded: wait until collapsed via spring close, then begin free-drag!
        if self.drag_pending_after_collapse {
            let primary_down =
                unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
            if !primary_down {
                self.drag_pending_after_collapse = false;
            } else if self.open_spring.pos < 0.18 {
                self.drag_pending_after_collapse = false;
                self.dragging_free = true;
                self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                self.prev_monitor_before_drag = self.active_monitor_id.clone();
                self.monitors = enumerate_monitors();
                self.prev_snapped_center = false;
                self.drag_ghost_rect = None;
                self.cursor_outside_work = None;
                self.drag_grab_offset = Vec2::ZERO;
                self.pos_spring.set_params_ratio(280.0, 0.62);
            }
        }

        // Free drag ANYWHERE on screen with magnetic edge snapping, center detent, off-screen safety & Esc cancel
        let perf_drag_override =
            self.perf.scenario.as_deref() == Some("drag") && self.perf.scenario_phase == 1;
        let capture_drag_guides =
            self.capture_scenario.as_deref() == Some("drag-guides") && self.capture_phase == 1;
        let capture_drag_anim =
            self.capture_scenario.as_deref() == Some("drag-anim") && self.capture_phase == 1;
        if self.dragging_free {
            let esc_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape))
                || unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 };
            let primary_down = perf_drag_override
                || capture_drag_guides
                || capture_drag_anim
                || unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };

            if esc_pressed {
                // Cancel drag and spring back to previous dock & monitor with a small "cancelled" shake!
                self.dragging_free = false;
                self.active_snap = None;
                self.prev_snapped_center = false;
                self.cursor_outside_work = None;
                let (prev_edge, prev_ratio) = self.prev_dock_before_drag;
                let changed_mon = self.active_monitor_id != self.prev_monitor_before_drag;
                self.active_monitor_id = self.prev_monitor_before_drag.clone();
                work = self.active_monitor().work_rect_for_ppp(ppp);
                self.last_work_rect = work;
                self.cfg.dock_edge = prev_edge;
                self.cfg.dock_ratio = prev_ratio;
                let dest_rect = docked_slot_rect(
                    work,
                    prev_edge,
                    prev_ratio,
                    self.current_collapsed_size(prev_edge),
                );
                if changed_mon {
                    let need_win = compact_dock_window_rect(
                        work,
                        prev_edge,
                        prev_ratio,
                        dest_rect.size(),
                        0.0,
                    );
                    self.apply_window_rect(ctx, need_win);
                    self.pos_spring.snap_to(dest_rect.center());
                } else if self.cfg.physics_enabled {
                    self.pos_spring.set_params_ratio(230.0, 0.50);
                    self.w_spring.set_params_ratio(260.0, 0.56);
                    self.h_spring.set_params_ratio(260.0, 0.56);
                    self.pos_spring.x.impulse(280.0);
                    self.blob.poke_dir(Vec2::new(1.0, 0.0), 110.0);
                    self.landing_pending = true;
                } else {
                    self.pos_spring.set_params_ratio(280.0, 0.94);
                }
                self.pos_spring.set_target(dest_rect.center());
                self.w_spring.target = dest_rect.width();
                self.h_spring.target = dest_rect.height();
                self.r_spring.target = 16.0;
            } else if primary_down {
                let maybe_cur = if perf_drag_override {
                    let el = self.perf.scenario_start.elapsed().as_secs_f32();
                    Some(Pos2::new(
                        work.center().x + (el * 1.4).sin() * (work.width() * 0.42),
                        work.center().y + (el * 1.9).cos() * (work.height() * 0.42),
                    ))
                } else if capture_drag_guides {
                    // Position inside Right edge snap zone near center so crosshair, edge bands,
                    // RIGHT chip, CENTER chip, translucent ghost preview, goo neck, and readout chip all appear!
                    Some(Pos2::new(work.right() - 82.0, work.center().y - 10.0))
                } else if capture_drag_anim {
                    // Smooth curved arc from Top-center across center crosshair into Right-center snap zone
                    let u =
                        ((self.capture_start.elapsed().as_secs_f32() - 0.55) / 2.1).clamp(0.0, 1.0);
                    let s = u * u * (3.0 - 2.0 * u);
                    let p0 = Pos2::new(work.center().x, work.top() + 24.0);
                    let p1 = Pos2::new(
                        work.center().x + work.width() * 0.12,
                        work.center().y - 30.0,
                    );
                    let p2 = Pos2::new(work.right() - 48.0, work.center().y);
                    let inv = 1.0 - s;
                    Some(Pos2::new(
                        inv * inv * p0.x + 2.0 * inv * s * p1.x + s * s * p2.x,
                        inv * inv * p0.y + 2.0 * inv * s * p1.y + s * s * p2.y,
                    ))
                } else {
                    // Seamlessly switch active monitor when cursor crosses into another display
                    if let Some((px, py)) = get_cursor_physical() {
                        if let Some(m_idx) = monitor_containing_point_px(&self.monitors, px, py) {
                            let new_id = self.monitors[m_idx].id.clone();
                            if new_id != self.active_monitor_id {
                                self.active_monitor_id = new_id;
                                work = self.monitors[m_idx].work_rect_for_ppp(ppp);
                                self.last_work_rect = work;
                                self.active_snap = None;
                                self.drag_ghost_rect = None;
                                self.prev_snapped_center = false;
                            }
                        }
                        Some(Pos2::new(px as f32 / ppp, py as f32 / ppp))
                    } else {
                        None
                    }
                };
                if let Some(screen_cur) = maybe_cur {
                    // Track if cursor leaves the primary work area (second monitor / past edge)
                    let outside = !work.contains(screen_cur);
                    self.cursor_outside_work = outside.then_some(screen_cur);
                    let raw_target = if outside {
                        Pos2::new(
                            screen_cur.x.clamp(work.left(), work.right()),
                            screen_cur.y.clamp(work.top(), work.bottom()),
                        )
                    } else {
                        screen_cur + self.drag_grab_offset
                    };

                    // Magnetic edge zones (SNAP_RADIUS = 96px)
                    let snap_opt = compute_magnetic_snap(raw_target, work, horiz_pill, vert_pill);
                    self.active_snap = snap_opt;

                    // Small haptic-feel bounce when clicking into the center detent (~4% of edge center)
                    let now_center = snap_opt.map(|m| m.snapped_center).unwrap_or(false);
                    if now_center
                        && !self.prev_snapped_center
                        && self.cfg.physics_enabled
                        && self.win_anim_enabled
                    {
                        self.scale_spring.x.impulse(0.24);
                        self.scale_spring.y.impulse(0.24);
                        if let Some(ms) = snap_opt {
                            self.blob.poke_dir(edge_inward_dir(ms.edge), 48.0);
                        }
                    }
                    self.prev_snapped_center = now_center;

                    let (pull_target, desired_pill_sz) = if let Some(ms) = snap_opt {
                        let base_pull = 0.36 * ms.strength * ms.strength;
                        let center_boost = if ms.snapped_center { 0.18 } else { 0.0 };
                        let pull = (base_pull + center_boost).min(0.62);
                        let target_c = Pos2::new(
                            lerp(raw_target.x, ms.ghost_rect.center().x, pull),
                            lerp(raw_target.y, ms.ghost_rect.center().y, pull),
                        );
                        // Animate translucent ghost sliding along edge
                        let next_ghost = if !self.win_anim_enabled {
                            ms.ghost_rect
                        } else if let Some(prev_g) = self.drag_ghost_rect {
                            let same_orient = (prev_g.width() - ms.ghost_rect.width()).abs() < 4.0;
                            if same_orient {
                                let k = (dt * 20.0).clamp(0.15, 1.0);
                                Rect::from_min_max(
                                    Pos2::new(
                                        lerp(prev_g.min.x, ms.ghost_rect.min.x, k),
                                        lerp(prev_g.min.y, ms.ghost_rect.min.y, k),
                                    ),
                                    Pos2::new(
                                        lerp(prev_g.max.x, ms.ghost_rect.max.x, k),
                                        lerp(prev_g.max.y, ms.ghost_rect.max.y, k),
                                    ),
                                )
                            } else {
                                ms.ghost_rect
                            }
                        } else {
                            ms.ghost_rect
                        };
                        self.drag_ghost_rect = Some(next_ghost);
                        (
                            clamp_blob_in_work_area(target_c, ms.ghost_rect.size(), work),
                            ms.ghost_rect.size(),
                        )
                    } else {
                        self.drag_ghost_rect = None;
                        let col = self.current_collapsed_size(self.cfg.dock_edge);
                        let clamped = clamp_blob_in_work_area(raw_target, col, work);
                        (clamped, col)
                    };

                    // Update live position readout string (tabular monospace)
                    let mon_prefix = if self.monitors.len() > 1 {
                        format!(
                            "D{} · ",
                            self.active_monitor().short_label.trim_end_matches('*')
                        )
                    } else {
                        String::new()
                    };
                    let (_, _, _, nearest_dist, _) =
                        nearest_edge_slot(pull_target, work, horiz_pill, vert_pill);
                    self.last_drag_readout = if let Some(ms) = snap_opt {
                        let edge_name = match ms.edge {
                            DockEdge::Top => "Top",
                            DockEdge::Bottom => "Bottom",
                            DockEdge::Left => "Left",
                            DockEdge::Right => "Right",
                        };
                        if ms.snapped_center {
                            format!(
                                "{}{} · center · {:>3.0}px",
                                mon_prefix, edge_name, ms.distance
                            )
                        } else {
                            format!(
                                "{}{} · {:>2.0}% · {:>3.0}px",
                                mon_prefix,
                                edge_name,
                                ms.ratio * 100.0,
                                ms.distance
                            )
                        }
                    } else {
                        format!("{}Free · {:>3.0}px", mon_prefix, nearest_dist)
                    };

                    self.pos_spring.set_params_ratio(285.0, 0.62);
                    self.pos_spring.set_target(pull_target);
                    self.w_spring.set_params_ratio(260.0, 0.60);
                    self.h_spring.set_params_ratio(260.0, 0.60);
                    self.w_spring.target = desired_pill_sz.x;
                    self.h_spring.target = desired_pill_sz.y;
                    self.r_spring.target = 16.0;
                }
            } else {
                // Released! Glide into snapped edge (or nearest edge unless allow_floating)
                self.dragging_free = false;
                self.prev_snapped_center = false;
                self.cursor_outside_work = None;
                let cur_c = self.pos_spring.pos();
                let (dest_edge, dest_ratio, dest_rect) = if let Some(ms) = self.active_snap {
                    (ms.edge, ms.ratio, ms.ghost_rect)
                } else if !self.cfg.allow_floating {
                    let (e, r, _, _, gr) = nearest_edge_slot(cur_c, work, horiz_pill, vert_pill);
                    (e, r, gr)
                } else {
                    let sz = self.current_collapsed_size(self.cfg.dock_edge);
                    (
                        self.cfg.dock_edge,
                        self.cfg.dock_ratio,
                        Rect::from_center_size(cur_c, sz),
                    )
                };

                self.active_snap = None;
                self.cfg.dock_edge = dest_edge;
                self.cfg.dock_ratio = dest_ratio;
                let active_mon = self.active_monitor();
                self.cfg.monitor_id = if active_mon.is_primary {
                    None
                } else {
                    Some(active_mon.id.clone())
                };
                save_config(&self.cfg);

                if !self.win_anim_enabled {
                    self.pos_spring.set_params_ratio(1400.0, 1.0);
                    self.w_spring.set_params_ratio(1400.0, 1.0);
                    self.h_spring.set_params_ratio(1400.0, 1.0);
                } else if self.cfg.physics_enabled {
                    self.pos_spring.set_params_ratio(220.0, 0.52);
                    self.w_spring.set_params_ratio(260.0, 0.54);
                    self.h_spring.set_params_ratio(260.0, 0.54);
                    self.landing_pending = true;
                } else {
                    self.pos_spring.set_params_ratio(280.0, 0.94);
                }
                self.pos_spring.set_target(dest_rect.center());
                self.w_spring.target = dest_rect.width();
                self.h_spring.target = dest_rect.height();
                self.r_spring.target = 16.0;
            }
        }

        // Fast fade-in (~120ms) / fade-out (~200ms) for Drag Guides overlay (static if Reduce Motion)
        if !self.cfg.show_drag_guides {
            self.drag_guide_alpha = 0.0;
        } else if !self.win_anim_enabled {
            self.drag_guide_alpha = if self.dragging_free { 1.0 } else { 0.0 };
        } else if self.dragging_free {
            self.drag_guide_alpha = (self.drag_guide_alpha + dt / 0.12).min(1.0);
        } else if self.drag_guide_alpha > 0.0 {
            self.drag_guide_alpha = (self.drag_guide_alpha - dt / 0.20).max(0.0);
            if self.drag_guide_alpha <= 0.001 {
                self.drag_guide_alpha = 0.0;
                self.drag_ghost_rect = None;
            }
        }

        // Advance all interaction-driven springs at fixed 1/240s substeps
        self.pos_spring.step(dt);
        self.w_spring.step(dt);
        self.h_spring.step(dt);
        self.r_spring.step(dt);
        self.open_spring.step(dt);
        self.scale_spring.step(dt);
        self.hover_lean.step(dt);

        // Landing thud squash + ripple when free-drag release arrives at docked edge
        if self.landing_pending && !self.dragging_free {
            let dist_to_slot =
                (self.pos_spring.pos() - self.pos_spring.x.target_pos(&self.pos_spring.y)).length();
            if dist_to_slot < 10.0 {
                self.landing_pending = false;
                if self.cfg.physics_enabled && self.win_anim_enabled {
                    let inward = edge_inward_dir(self.cfg.dock_edge);
                    // Squash against the edge on landing
                    if inward.y.abs() > 0.5 {
                        self.scale_spring.x.impulse(0.65);
                        self.scale_spring.y.impulse(-0.75);
                    } else {
                        self.scale_spring.x.impulse(-0.75);
                        self.scale_spring.y.impulse(0.65);
                    }
                    self.blob.poke_dir(-inward, 140.0);
                    let r_max = self.w_spring.pos.max(self.h_spring.pos) * 0.45;
                    self.ripples
                        .push(Ripple::new(self.pos_spring.pos(), 10.0, r_max, 0.36));
                }
            }
        }

        // Advance ripples
        self.ripples.retain_mut(|rip| rip.step(dt));

        // Compute current spring-animated rect (anchored cleanly on docked bezel when not dragging)
        let raw_w = self.w_spring.pos.max(24.0);
        let raw_h = self.h_spring.pos.max(20.0);
        let docked_now =
            !self.dragging_free && !self.landing_pending && self.pos_spring.is_settled();

        let elapsed_total = self.start_instant.elapsed().as_secs_f32();
        let center_with_lean = self.pos_spring.pos() + self.hover_lean.pos().to_vec2();
        let raw_blob_screen = if docked_now {
            // Keep screen-bezel edge pixel-flush when settled on an edge
            let r = Rect::from_center_size(center_with_lean, Vec2::new(raw_w, raw_h));
            match self.cfg.dock_edge {
                DockEdge::Top => {
                    Rect::from_min_size(Pos2::new(r.left(), work.top()), Vec2::new(raw_w, raw_h))
                }
                DockEdge::Bottom => Rect::from_min_size(
                    Pos2::new(r.left(), work.bottom() - raw_h),
                    Vec2::new(raw_w, raw_h),
                ),
                DockEdge::Left => {
                    Rect::from_min_size(Pos2::new(work.left(), r.top()), Vec2::new(raw_w, raw_h))
                }
                DockEdge::Right => Rect::from_min_size(
                    Pos2::new(work.right() - raw_w, r.top()),
                    Vec2::new(raw_w, raw_h),
                ),
            }
        } else {
            Rect::from_center_size(center_with_lean, Vec2::new(raw_w, raw_h))
        };
        let win_off = self.win_rect.min.to_vec2();
        let blob_rect = snap_rect(raw_blob_screen.translate(-win_off), ppp);
        let corner_r = self.r_spring.pos.max(6.0);
        let anchor_edge = if self.dragging_free || self.landing_pending {
            None
        } else {
            Some(self.cfg.dock_edge)
        };

        // Fixed 48-point corner-weighted perimeter while wobbling/dragging;
        // exact rigid plain rounded rect once all springs & blob settle to rest!
        let blob_settled_now = self.blob.is_settled();
        let use_exact_rect = !self.cfg.physics_enabled || (blob_settled_now && !self.dragging_free);
        let (rest_pts, anchor_weights) = if use_exact_rect {
            (Vec::new(), Vec::new())
        } else {
            sample_rounded_rect_perimeter(blob_rect, anchor_edge, corner_r)
        };
        if self.cfg.physics_enabled && !blob_settled_now {
            self.blob.step(dt, &anchor_weights);
        } else if !self.cfg.physics_enabled {
            self.blob.settle_if_close();
        }

        // Snap cleanly to rest once within 0.05px and 0.05px/s so settled panel/pill is a rigid rounded rect
        let settled = !self.dragging_free
            && !self.drag_pending_after_collapse
            && self.drag_guide_alpha <= 0.005
            && self.settle_all_if_close();
        if settled && !self.target_open {
            if self.show_settings {
                self.show_settings = false;
            }
            if let Some(t0) = self.close_session_start.take() {
                let ms = t0.elapsed().as_secs_f32() * 1000.0;
                self.debug_log_lines.push(format!(
                    "CLOSE_SETTLED ms={:.1} updates={} open={:.4} w={:.1} h={:.1}",
                    ms,
                    self.close_update_counter,
                    self.open_spring.pos,
                    self.w_spring.pos,
                    self.h_spring.pos
                ));
            }
            if self.quit_after_close {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            // Schedule compact shrink 1 frame after settling (so final frame paints cleanly first)
            let target_col_win = compact_dock_window_rect(
                work,
                self.cfg.dock_edge,
                self.cfg.dock_ratio,
                self.current_collapsed_size(self.cfg.dock_edge),
                0.0,
            );
            let needs_shrink = (self.win_rect.width() - target_col_win.width()).abs() > 1.0
                || (self.win_rect.height() - target_col_win.height()).abs() > 1.0;
            if needs_shrink && self.compact_shrink_at.is_none() {
                self.compact_shrink_at = Some(now + Duration::from_millis(20));
            }
        } else if let Some(t0) = self.close_session_start {
            self.close_update_counter += 1;
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.debug_log_lines.push(format!(
                "CLOSE_FRAME #{} ms={:.1} open={:.4} w={:.1} h={:.1}",
                self.close_update_counter,
                ms,
                self.open_spring.pos,
                self.w_spring.pos,
                self.h_spring.pos
            ));
        }

        let dot_color = match snap.temp_c {
            Some(t) if t >= 85.0 => pal.semantic_crit,
            Some(t) if t >= 72.0 => pal.semantic_warn,
            _ => pal.semantic_ok,
        };

        let open_t = self.open_spring.pos.clamp(0.0, 1.0);
        let pill_alpha = pill_alpha_for_t(open_t);
        let body_alpha = dashboard_alpha_for_t(open_t);

        let local_work = work.translate(-win_off);
        let mut hit_local_rect = blob_rect;
        let overlay_active =
            self.dragging_free || self.landing_pending || self.drag_guide_alpha > 0.005;
        // Keep ROOT 100% transparent (while staying Visible(true) so Windows continues firing
        // RedrawRequested) whenever the drag overlay is owning the pill, and during frame 0 of
        // the exit handoff while ROOT resizes to the new docked rect.
        let paint_root_blob =
            !self.root_hidden_for_overlay || (!overlay_active && self.root_handoff_frames >= 1);
        let mut overlay_frame_data: Option<DragOverlayFrame> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                // Compute gooey neck (in local_work coordinates) for the active overlay
                let neck_local_poly = if self.dragging_free {
                    if let Some(ms) = self.active_snap {
                        if self.cfg.physics_enabled {
                            build_gooey_neck_polygon(blob_rect, ms.edge, local_work, SNAP_RADIUS)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else if self.cfg.physics_enabled && !self.pos_spring.is_settled() {
                    build_gooey_neck_polygon(
                        blob_rect,
                        self.cfg.dock_edge,
                        local_work,
                        SNAP_RADIUS * 0.85,
                    )
                } else {
                    None
                };

                // === 2. SOFT-BODY GOOEY BLOB SHELL (exact rigid rounded rect when settled) ===
                let scale_vec = Vec2::new(self.scale_spring.x.pos, self.scale_spring.y.pos);
                let drag_vel =
                    if self.cfg.physics_enabled && (self.dragging_free || self.landing_pending) {
                        self.pos_spring.vel()
                    } else {
                        Vec2::ZERO
                    };

                let shell_pts = if use_exact_rect {
                    let scaled_rect = if (scale_vec.x - 1.0).abs() > 0.001
                        || (scale_vec.y - 1.0).abs() > 0.001
                    {
                        let w = (blob_rect.width() * scale_vec.x).max(16.0);
                        let h = (blob_rect.height() * scale_vec.y).max(16.0);
                        match anchor_edge {
                            Some(DockEdge::Top) => Rect::from_min_size(
                                Pos2::new(blob_rect.center().x - w * 0.5, blob_rect.top()),
                                Vec2::new(w, h),
                            ),
                            Some(DockEdge::Bottom) => Rect::from_min_size(
                                Pos2::new(blob_rect.center().x - w * 0.5, blob_rect.bottom() - h),
                                Vec2::new(w, h),
                            ),
                            Some(DockEdge::Left) => Rect::from_min_size(
                                Pos2::new(blob_rect.left(), blob_rect.center().y - h * 0.5),
                                Vec2::new(w, h),
                            ),
                            Some(DockEdge::Right) => Rect::from_min_size(
                                Pos2::new(blob_rect.right() - w, blob_rect.center().y - h * 0.5),
                                Vec2::new(w, h),
                            ),
                            None => Rect::from_center_size(blob_rect.center(), Vec2::new(w, h)),
                        }
                    } else {
                        blob_rect
                    };
                    build_exact_rounded_rect(scaled_rect, anchor_edge, corner_r)
                } else {
                    let mut pts = self.blob.build_deformed_points(
                        &rest_pts,
                        &anchor_weights,
                        blob_rect.center(),
                        scale_vec,
                        drag_vel,
                        2,
                    );
                    // Prevent Catmull-Rom / wobble overshoot outside the docked bezel plane
                    if let Some(edge) = anchor_edge {
                        for p in &mut pts {
                            match edge {
                                DockEdge::Top => p.y = p.y.max(blob_rect.top()),
                                DockEdge::Bottom => p.y = p.y.min(blob_rect.bottom()),
                                DockEdge::Left => p.x = p.x.max(blob_rect.left()),
                                DockEdge::Right => p.x = p.x.min(blob_rect.right()),
                            }
                        }
                    }
                    pts
                };

                // Compute tight bounding box for accurate WS_EX_TRANSPARENT hit-testing
                let mut bb = blob_rect;
                for &p in &shell_pts {
                    bb.extend_with(p);
                }
                hit_local_rect = bb.expand(6.0);

                let border_col = if self.dragging_free {
                    with_alpha(pal.accent, 0.85)
                } else {
                    pal.hairline(0.85)
                };

                if paint_root_blob {
                    // Filled anti-aliased shell with Stroke::NONE (prevents mitered corner spikes!)
                    ui.painter().add(Shape::convex_polygon(
                        shell_pts.clone(),
                        pal.bg_window,
                        Stroke::NONE,
                    ));
                    // Free-edge 1px border (skips flush docked bezel so zero corner sliver ever appears!)
                    draw_free_contour_stroke(
                        ui.painter(),
                        &shell_pts,
                        blob_rect,
                        anchor_edge,
                        Stroke::new(1.0_f32, border_col),
                    );

                    // Subtle 1px top inner highlight only when top edge is free (never over Top bezel corners)
                    if anchor_edge != Some(DockEdge::Top) {
                        let hl_inset = corner_r.min(blob_rect.width() * 0.3);
                        ui.painter().line_segment(
                            [
                                Pos2::new(blob_rect.left() + hl_inset, blob_rect.top() + 1.0),
                                Pos2::new(blob_rect.right() - hl_inset, blob_rect.top() + 1.0),
                            ],
                            Stroke::new(1.0_f32, pal.top_highlight(0.8)),
                        );
                    }

                    // Expanding accent ripple rings (click release & landing feedback)
                    for rip in &self.ripples {
                        let a = rip.alpha();
                        if a > 0.01 {
                            ui.painter().circle_stroke(
                                rip.center - win_off,
                                rip.radius,
                                Stroke::new(1.6_f32, with_alpha(pal.accent, a)),
                            );
                        }
                    }
                }

                // === 3. COLLAPSED PILL INTERACTION & RENDER ===
                let active_edge = self
                    .active_snap
                    .map(|s| s.edge)
                    .unwrap_or(self.cfg.dock_edge);
                let col_sz = self.current_collapsed_size(active_edge);
                let fixed_pill_rect = if self.dragging_free || self.landing_pending {
                    Rect::from_center_size(blob_rect.center(), col_sz)
                } else {
                    snap_rect(
                        docked_slot_rect(
                            local_work,
                            self.cfg.dock_edge,
                            self.cfg.dock_ratio,
                            col_sz,
                        ),
                        ppp,
                    )
                };

                if pill_alpha > 0.01 {
                    let pill_resp = ui.interact(
                        blob_rect,
                        ui.id().with("collapsed_pill"),
                        Sense::click_and_drag(),
                    );

                    // Hover enter subtle lean toward cursor
                    let hovered = pill_resp.hovered();
                    if self.cfg.physics_enabled {
                        if hovered && !self.dragging_free {
                            if let Some(hp) = pill_resp.hover_pos() {
                                let raw_d = hp - blob_rect.center();
                                let len = raw_d.length();
                                let d = if len > 40.0 {
                                    raw_d / len
                                } else {
                                    raw_d / 40.0
                                };
                                self.hover_lean.set_target(Pos2::new(d.x * 2.5, d.y * 2.5));
                                if !self.was_hovered && !rest_pts.is_empty() {
                                    self.blob.poke_at(&rest_pts, hp, d * 55.0, 50.0);
                                } else if !self.was_hovered {
                                    self.blob.poke_dir(d, 48.0);
                                }
                            }
                        } else {
                            self.hover_lean.set_target(Pos2::ZERO);
                        }
                    }
                    self.was_hovered = hovered;

                    // Press squash (~0.94 scale + local dent inward at press point)
                    if pill_resp.is_pointer_button_down_on() && !self.dragging_free {
                        if !self.press_down_on_blob && self.cfg.physics_enabled {
                            self.press_down_on_blob = true;
                            self.scale_spring.set_target(Pos2::new(0.94, 0.94));
                            if let Some(pp) = pill_resp.interact_pointer_pos() {
                                let (rp, _) =
                                    sample_rounded_rect_perimeter(blob_rect, anchor_edge, corner_r);
                                self.blob.dent_at(&rp, blob_rect.center(), pp, 110.0);
                            }
                        }
                    } else if self.press_down_on_blob {
                        self.press_down_on_blob = false;
                        self.scale_spring.set_target(Pos2::new(1.0, 1.0));
                    }

                    // Start free-drag only after moving past threshold (so normal clicks never snap!)
                    if pill_resp.dragged()
                        && !self.dragging_free
                        && pill_resp.drag_delta().length() > 0.5
                    {
                        if let (Some(origin), Some(cur)) = (
                            ctx.input(|i| i.pointer.press_origin()),
                            pill_resp.interact_pointer_pos(),
                        ) {
                            if (cur - origin).length() >= DRAG_START_THRESHOLD {
                                self.dragging_free = true;
                                self.prev_dock_before_drag =
                                    (self.cfg.dock_edge, self.cfg.dock_ratio);
                                self.prev_monitor_before_drag = self.active_monitor_id.clone();
                                self.monitors = enumerate_monitors();
                                self.prev_snapped_center = false;
                                self.drag_ghost_rect = None;
                                self.cursor_outside_work = None;
                                self.press_down_on_blob = false;
                                self.scale_spring.set_target(Pos2::new(1.0, 1.0));
                                self.drag_grab_offset = blob_rect.center() - cur;
                            }
                        }
                    } else if pill_resp.double_clicked() && !self.dragging_free {
                        // Double-click pill springs it back to Top-center!
                        self.last_pill_click = None;
                        self.reset_position_to_top_center(ctx, work);
                    } else if pill_resp.clicked() && !self.dragging_free {
                        let is_dbl = self
                            .last_pill_click
                            .map(|t| now.duration_since(t) <= Duration::from_millis(340))
                            .unwrap_or(false);
                        if is_dbl {
                            self.last_pill_click = None;
                            self.request_close(ctx, work, "double_click_reset");
                            self.reset_position_to_top_center(ctx, work);
                        } else {
                            self.last_pill_click = Some(now);
                            // Release bounce + accent ripple + spring open!
                            if self.cfg.physics_enabled {
                                self.scale_spring.set_target(Pos2::new(1.0, 1.0));
                                self.scale_spring.x.impulse(0.65);
                                self.scale_spring.y.impulse(0.65);
                                let rip_c = pill_resp
                                    .interact_pointer_pos()
                                    .unwrap_or_else(|| blob_rect.center())
                                    + win_off;
                                self.ripples.push(Ripple::new(rip_c, 8.0, 56.0, 0.34));
                            }
                            self.request_open(ctx, work);
                        }
                    }

                    if paint_root_blob {
                        let pill_painter = ui.painter().with_clip_rect(blob_rect.shrink(2.0));
                        draw_collapsed_pill_cached(
                            &pill_painter,
                            &mut self.pill_cache,
                            fixed_pill_rect,
                            active_edge,
                            &snap,
                            &self.cfg.pill_metrics,
                            dot_color,
                            &pal,
                            pill_alpha,
                        );
                    }
                }

                let overlay_active_now =
                    self.dragging_free || self.landing_pending || self.drag_guide_alpha > 0.005;
                if overlay_active_now {
                    overlay_frame_data = Some(DragOverlayFrame {
                        work,
                        blob_screen: blob_rect.translate(win_off),
                        shell_screen_pts: shell_pts.iter().map(|&p| p + win_off).collect(),
                        anchor_edge,
                        corner_r,
                        active_snap: self.active_snap,
                        ghost_screen: self.drag_ghost_rect,
                        cursor_outside_work: self.cursor_outside_work,
                        readout: self.last_drag_readout.clone(),
                        show_drag_guides: self.cfg.show_drag_guides,
                        drag_guide_alpha: self.drag_guide_alpha,
                        guide_intensity: self.cfg.guide_intensity,
                        win_anim_enabled: self.win_anim_enabled,
                        elapsed_total,
                        pal,
                        border_col,
                        dot_color,
                        pill_alpha,
                        active_edge,
                        fixed_pill_screen: fixed_pill_rect.translate(win_off),
                        snap: snap.clone(),
                        pill_metrics: self.cfg.pill_metrics,
                        ripples: self.ripples.clone(),
                        neck_screen_poly: neck_local_poly
                            .map(|pts| pts.into_iter().map(|p| p + win_off).collect()),
                        dragging_free: self.dragging_free,
                    });
                }

                // === 4. CRISP UNWARPED EXPANDED DASHBOARD (skipped completely when collapsed!) ===
                if body_alpha > 0.005 {
                    let exp_sz = self.current_expanded_size();
                    let panel_rect = snap_rect(
                        docked_slot_rect(
                            local_work,
                            self.cfg.dock_edge,
                            self.cfg.dock_ratio,
                            exp_sz,
                        ),
                        ppp,
                    );
                    let content_rect = Rect::from_min_size(
                        Pos2::new(panel_rect.left() + WIN_PAD, panel_rect.top() + WIN_PAD),
                        Vec2::new(EXPANDED_W - WIN_PAD * 2.0, exp_sz.y - WIN_PAD * 2.0),
                    );

                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
                    child.set_clip_rect(blob_rect.shrink(6.0));

                    let slide_vec = |amount: f32| match self.cfg.dock_edge {
                        DockEdge::Top => Vec2::new(0.0, amount),
                        DockEdge::Bottom => Vec2::new(0.0, -amount),
                        DockEdge::Left => Vec2::new(amount, 0.0),
                        DockEdge::Right => Vec2::new(-amount, 0.0),
                    };

                    let hdr_a = smoothstep(0.15, 0.55, open_t);
                    let hdr_slide = slide_vec((1.0 - hdr_a) * 6.0);
                    if hdr_a > 0.01 {
                        let (header_rect, _) = child.allocate_exact_size(
                            Vec2::new(content_rect.width(), 28.0),
                            Sense::hover(),
                        );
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
                        let hdr_resp = child
                            .interact(
                                drag_zone,
                                ui.id().with("header_dock_drag"),
                                Sense::click_and_drag(),
                            )
                            .on_hover_text("Click to collapse · Hold & drag anywhere to dock");

                        if hdr_resp.clicked() {
                            if self.cfg.physics_enabled {
                                let c = hdr_resp
                                    .interact_pointer_pos()
                                    .unwrap_or_else(|| header_rect.center())
                                    + win_off;
                                self.ripples.push(Ripple::new(c, 6.0, 44.0, 0.28));
                            }
                            self.request_close(ctx, work, "header_click");
                        } else if hdr_resp.dragged() && !self.drag_pending_after_collapse {
                            if let (Some(origin), Some(cur)) = (
                                ctx.input(|i| i.pointer.press_origin()),
                                hdr_resp.interact_pointer_pos(),
                            ) {
                                if (cur - origin).length() >= DRAG_START_THRESHOLD {
                                    // Collapse with springy animation first, then transition to free drag!
                                    self.drag_pending_after_collapse = true;
                                    self.request_close(ctx, work, "drag_while_expanded");
                                }
                            }
                        }

                        // Status dot with subtle soft glow
                        let dot_center =
                            Pos2::new(header_rect.left() + 6.0, header_rect.center().y);
                        child.painter().circle_filled(
                            dot_center,
                            7.0,
                            with_alpha(dot_color, hdr_a * 0.18),
                        );
                        child.painter().circle_filled(
                            dot_center,
                            3.5,
                            with_alpha(dot_color, hdr_a),
                        );

                        child.painter().text(
                            Pos2::new(header_rect.left() + 20.0, header_rect.center().y),
                            Align2::LEFT_CENTER,
                            if self.show_settings {
                                "Settings"
                            } else {
                                "NOTCHelemetry"
                            },
                            FontId::new(13.0, font_semibold()),
                            with_alpha(pal.text_primary, hdr_a),
                        );

                        // 1. Settings / Back button
                        if draw_circle_icon_btn(
                            &mut child,
                            set_rect,
                            self.show_settings,
                            &pal,
                            hdr_a,
                            "set_btn",
                            if self.show_settings {
                                "Back"
                            } else {
                                "Settings"
                            },
                            |p, c, col| {
                                if self.show_settings {
                                    icons::draw_back_arrow(p, c, 12.0, col);
                                } else {
                                    icons::draw_cog(p, c, 5.8, col);
                                }
                            },
                        ) {
                            self.show_settings = !self.show_settings;
                            if self.show_settings {
                                self.startup_enabled = is_startup_enabled();
                                self.desktop_icon_enabled = is_desktop_shortcut_present();
                                self.monitors = enumerate_monitors();
                            }
                            if self.cfg.physics_enabled {
                                self.blob
                                    .poke_dir(edge_inward_dir(self.cfg.dock_edge), 55.0);
                            }
                        }

                        // 2. Push-Pin button
                        let pinned_now = self.pinned_open;
                        if draw_circle_icon_btn(
                            &mut child,
                            pin_rect,
                            pinned_now,
                            &pal,
                            hdr_a,
                            "pin_btn",
                            if pinned_now { "Unpin" } else { "Keep open" },
                            |p, c, col| icons::draw_pushpin(p, c, 12.0, col, pinned_now),
                        ) {
                            self.pinned_open = !self.pinned_open;
                        }

                        // 3. Collapse chevron (always routes through request_close)
                        let edge_now = self.cfg.dock_edge;
                        if draw_circle_icon_btn(
                            &mut child,
                            collapse_rect,
                            false,
                            &pal,
                            hdr_a,
                            "collapse_btn",
                            "Collapse notch",
                            |p, c, col| icons::draw_collapse_chevron(p, c, 12.0, edge_now, col),
                        ) {
                            if self.cfg.physics_enabled {
                                self.ripples.push(Ripple::new(
                                    collapse_rect.center() + win_off,
                                    6.0,
                                    38.0,
                                    0.28,
                                ));
                            }
                            self.request_close(ctx, work, "collapse_chevron");
                        }

                        // 4. Close X (routes through request_close then exits)
                        if draw_circle_icon_btn(
                            &mut child,
                            close_rect,
                            false,
                            &pal,
                            hdr_a,
                            "close_btn",
                            "Quit NOTCHelemetry",
                            |p, c, col| icons::draw_close(p, c, 11.5, col),
                        ) {
                            self.quit_after_close = true;
                            self.request_close(ctx, work, "close_x");
                        }
                    }

                    child.add_space(12.0);

                    if self.show_settings {
                        self.render_settings(
                            &mut child,
                            ctx,
                            content_rect.width(),
                            work,
                            &pal,
                            open_t,
                        );
                    } else {
                        let cpu_history = self.cached_telemetry.cpu_history.clone();
                        self.render_telemetry(
                            &mut child,
                            ctx,
                            content_rect.width(),
                            &snap,
                            &cpu_history,
                            &pal,
                            open_t,
                        );
                    }
                }
            });

        // === 5. PRE-SIZED FULL-SCREEN DRAG OVERLAY VIEWPORT (zero 1-frame stretch on drag start!) ===
        // Stays `visible: false` with 0 repaints / 0 GL swaps when idle.
        let overlay_id = drag_overlay_id();
        let rect_diff = |a: Rect, b: Rect| {
            (a.left() - b.left()).abs() > 1.0
                || (a.top() - b.top()).abs() > 1.0
                || (a.width() - b.width()).abs() > 1.0
                || (a.height() - b.height()).abs() > 1.0
        };
        if let Some(frame_data) = overlay_frame_data {
            self.root_handoff_frames = 0;
            if rect_diff(self.overlay_rect, work) {
                self.overlay_rect = work;
                self.overlay_painted.store(false, Ordering::Release);
                self.overlay_wait_frames = 0;
            }
            if let Ok(mut shared_ov) = self.overlay_shared.lock() {
                shared_ov.frame = Some(frame_data);
            }
            // Show the pre-sized full-screen overlay immediately (Windows requires Visible(true)
            // for WM_PAINT/RedrawRequested), then clear ROOT to transparent once the overlay has
            // painted its first frame (zero stretch AND zero 1-frame blank blink!).
            self.overlay_shown = true;
            ctx.request_repaint_after_for(Duration::from_millis(1), overlay_id);
            if self.overlay_painted.load(Ordering::Acquire) || self.overlay_wait_frames >= 2 {
                self.root_hidden_for_overlay = true;
            } else {
                self.overlay_wait_frames = self.overlay_wait_frames.saturating_add(1);
            }
        } else if self.overlay_shown || self.root_hidden_for_overlay {
            // Frame 0: transparent ROOT resizes/moves to new docked rect (stretches only alpha=0).
            // Frame 1: ROOT paints its docked pill at the exact new rect.
            // Frame 2: hide overlay cleanly with zero stretch and zero blink.
            self.root_handoff_frames = self.root_handoff_frames.saturating_add(1);
            if self.root_handoff_frames >= 3 {
                self.root_hidden_for_overlay = false;
                self.overlay_shown = false;
                self.overlay_painted.store(false, Ordering::Release);
                self.overlay_wait_frames = 0;
                if let Ok(mut shared_ov) = self.overlay_shared.lock() {
                    shared_ov.frame = None;
                }
            }
        } else if rect_diff(self.overlay_rect, work) {
            // Keep the hidden overlay pre-sized to the active monitor while idle
            self.overlay_rect = work;
        }

        let ov_shared_ref = self.overlay_shared.clone();
        let ov_painted_ref = self.overlay_painted.clone();
        let overlay_builder = egui::ViewportBuilder::default()
            .with_title("NOTCHelemetry Drag Overlay")
            .with_position([
                self.overlay_rect.left().round(),
                self.overlay_rect.top().round(),
            ])
            .with_inner_size([
                self.overlay_rect.width().round().max(1.0),
                self.overlay_rect.height().round().max(1.0),
            ])
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_mouse_passthrough(true)
            .with_visible(self.overlay_shown);
        ctx.show_viewport_deferred(overlay_id, overlay_builder, move |ov_ctx, _class| {
            render_drag_overlay(ov_ctx, &ov_shared_ref, &ov_painted_ref);
        });

        // Update shared geometry & state for Condvar-sleeping watcher thread
        let hit_screen_rect = hit_local_rect.translate(win_off);

        let drag_guide_fading = self.cfg.show_drag_guides
            && self.win_anim_enabled
            && ((self.dragging_free && self.drag_guide_alpha < 0.999)
                || (!self.dragging_free && self.drag_guide_alpha > 0.001));

        // Interaction-driven animations ONLY (zero idle/ambient wake-ups!)
        let interactive_anim = !self.pos_spring.is_settled()
            || !self.w_spring.is_settled()
            || !self.h_spring.is_settled()
            || !self.r_spring.is_settled()
            || !self.open_spring.is_settled()
            || !self.scale_spring.is_settled()
            || !self.hover_lean.is_settled()
            || !self.blob.is_settled()
            || !self.ripples.is_empty()
            || self.dragging_free
            || self.drag_pending_after_collapse
            || self.landing_pending
            || drag_guide_fading
            || self.compact_shrink_at.is_some()
            || self.overlay_shown
            || self.root_hidden_for_overlay;

        self.was_animating = interactive_anim;
        self.anim_active.store(interactive_anim, Ordering::Relaxed);
        self.telemetry.set_sample_mask(compute_sample_mask(
            self.target_open,
            &self.cfg.pill_metrics,
        ));

        // Determine if OS window has transparent margins around the blob (needs passthrough tracking)
        let has_transparent_margin = (self.win_rect.width() - blob_rect.width()).abs() > 2.0
            || (self.win_rect.height() - blob_rect.height()).abs() > 2.0;

        let mut should_notify_watcher = false;
        if let Ok(mut st) = self.shared.0.lock() {
            let prev_watch = st.is_open || st.dragging || st.needs_passthrough_watch;
            st.work_rect = work;
            st.hit_rect = hit_screen_rect;
            st.is_open = self.target_open && self.open_spring.pos > 0.5;
            st.pinned = self.pinned_open || self.show_settings || self.dialog_open;
            st.in_settings = self.show_settings || self.dialog_open;
            st.dragging = self.dragging_free || self.drag_pending_after_collapse;
            st.needs_passthrough_watch = has_transparent_margin && !st.dragging && !st.in_settings;
            if self.root_hidden_for_overlay && overlay_active {
                st.want_passthrough = true;
                desired_passthrough = true;
            } else if st.dragging || st.in_settings || !has_transparent_margin {
                st.want_passthrough = false;
                desired_passthrough = false;
            }
            let next_watch =
                st.is_open || st.dragging || st.needs_passthrough_watch || interactive_anim;
            if next_watch && !prev_watch {
                should_notify_watcher = true;
            }
        }
        if should_notify_watcher {
            self.wake_watcher();
        }

        // Apply WS_EX_TRANSPARENT click-through ONLY when target state actually changes
        if desired_passthrough != self.passthrough_applied {
            self.passthrough_applied = desired_passthrough;
            self.perf.vp_cmds += 1;
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(desired_passthrough));
        }

        // Strict repaint discipline: ZERO repaints when resting (only the 1 Hz telemetry tick wakes UI!)
        if interactive_anim {
            self.perf.repaint_calls += 1;
            let frame_ms = if self.dragging_free { 33 } else { 16 };
            let rem = Duration::from_millis(frame_ms).saturating_sub(update_t0.elapsed());
            if rem.is_zero() {
                request_single_repaint(ctx);
            } else {
                ctx.request_repaint_after(rem);
            }
        }

        // Automated clean capture driver (--capture-scenario=<name>) for reproducible docs screenshots/GIFs
        if let Some(sc) = self.capture_scenario.clone() {
            let el = self.capture_start.elapsed().as_secs_f32();
            match sc.as_str() {
                "pill-top" | "pill-bottom" | "pill-left" | "pill-right" | "hero-collapsed-top" => {
                    if !self.capture_rect_written && el >= 0.35 {
                        self.capture_rect_written = true;
                        let r = raw_blob_screen;
                        let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
                        let _ = std::fs::write(
                            p,
                            format!(
                                "{} {} {} {}",
                                (r.left() * ppp).round() as i32,
                                (r.top() * ppp).round() as i32,
                                (r.width() * ppp).round() as i32,
                                (r.height() * ppp).round() as i32
                            ),
                        );
                    }
                    if el < 0.4 {
                        ctx.request_repaint_after(Duration::from_millis(20));
                    }
                }
                "panel-dark" | "panel-light" | "panel-custom" | "settings" | "quicklaunch" => {
                    if self.capture_phase == 0 && el >= 0.15 {
                        self.capture_phase = 1;
                        self.pinned_open = true;
                        if sc == "settings" {
                            self.show_settings = true;
                        }
                        self.request_open(ctx, work);
                    } else if self.capture_phase == 1 && el >= 1.35 && self.all_springs_settled() {
                        self.capture_phase = 2;
                        if !self.capture_rect_written {
                            self.capture_rect_written = true;
                            let r = raw_blob_screen;
                            let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
                            let _ = std::fs::write(
                                p,
                                format!(
                                    "{} {} {} {}",
                                    (r.left() * ppp).round() as i32,
                                    (r.top() * ppp).round() as i32,
                                    (r.width() * ppp).round() as i32,
                                    (r.height() * ppp).round() as i32
                                ),
                            );
                        }
                    } else if self.capture_phase < 2 {
                        ctx.request_repaint_after(Duration::from_millis(20));
                    }
                }
                "drag-guides" => {
                    if self.capture_phase == 0 && el >= 0.15 {
                        self.capture_phase = 1;
                        self.dragging_free = true;
                        self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                        ctx.request_repaint();
                    } else if self.capture_phase == 1 && el >= 1.1 && !self.capture_rect_written {
                        self.capture_rect_written = true;
                        let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
                        let _ = std::fs::write(
                            p,
                            format!(
                                "{} {} {} {}",
                                (work.left() * ppp).round() as i32,
                                (work.top() * ppp).round() as i32,
                                (work.width() * ppp).round() as i32,
                                (work.height() * ppp).round() as i32
                            ),
                        );
                    }
                }
                "hero-anim" => {
                    if !self.capture_rect_written && el >= 0.10 {
                        self.capture_rect_written = true;
                        let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
                        let _ = std::fs::write(p, "READY");
                    }
                    if self.capture_phase == 0 && el >= 0.65 {
                        self.capture_phase = 1;
                        self.pinned_open = true;
                        self.request_open(ctx, work);
                    } else if self.capture_phase == 1 && el >= 3.15 {
                        self.capture_phase = 2;
                        self.pinned_open = false;
                        self.request_close(ctx, work, "capture_hero");
                    } else if el >= 4.7 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(20));
                    }
                }
                "drag-anim" => {
                    if !self.capture_rect_written && el >= 0.10 {
                        self.capture_rect_written = true;
                        let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
                        let _ = std::fs::write(p, "READY");
                    }
                    if self.capture_phase == 0 && el >= 0.55 {
                        self.capture_phase = 1;
                        self.dragging_free = true;
                        self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                        ctx.request_repaint();
                    } else if self.capture_phase == 1 && el >= 2.85 {
                        self.capture_phase = 2;
                        // Release! Springs into Right-center with landing squash + ripple
                    } else if el >= 4.4 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(20));
                    }
                }
                _ => {}
            }
        }

        // Optional automated perf scenario driver (NOTCH_PERF_SCENARIO)
        if let Some(sc) = self.perf.scenario.clone() {
            let el = self.perf.scenario_start.elapsed().as_secs_f32();
            match sc.as_str() {
                "collapsed_idle" => {
                    if el >= 5.5 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                "open_static" => {
                    if self.perf.scenario_phase == 0 && el >= 0.4 {
                        self.perf.scenario_phase = 1;
                        self.pinned_open = true;
                        self.request_open(ctx, work);
                    } else if el >= 6.5 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                "hover_panel" => {
                    if self.perf.scenario_phase == 0 && el >= 0.4 {
                        self.perf.scenario_phase = 1;
                        self.pinned_open = true;
                        self.request_open(ctx, work);
                    } else if self.perf.scenario_phase == 1 && el >= 1.5 {
                        self.perf.scenario_phase = 2;
                        let cx = (work.center().x * ppp) as i32;
                        let cy = ((work.top() + 85.0) * ppp) as i32;
                        unsafe {
                            let _ = SetCursorPos(cx, cy);
                        }
                    } else if el >= 6.0 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                "chart_hover" => {
                    if self.perf.scenario_phase == 0 && el >= 0.4 {
                        self.perf.scenario_phase = 1;
                        self.pinned_open = true;
                        self.request_open(ctx, work);
                    } else if self.perf.scenario_phase == 1 && el >= 1.5 {
                        self.perf.scenario_phase = 2;
                        let cx = (work.center().x * ppp) as i32;
                        let cy = ((work.top() + 210.0) * ppp) as i32;
                        unsafe {
                            let _ = SetCursorPos(cx, cy);
                        }
                    } else if el >= 6.0 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                "anim" => {
                    if self.perf.scenario_phase == 0 && el >= 0.3 {
                        self.perf.scenario_phase = 1;
                        self.request_open(ctx, work);
                    } else if self.perf.scenario_phase == 1 && el >= 1.4 {
                        self.perf.scenario_phase = 2;
                        self.request_close(ctx, work, "perf_anim");
                    } else if self.perf.scenario_phase == 2 && el >= 2.5 {
                        self.perf.scenario_phase = 3;
                        self.request_open(ctx, work);
                    } else if self.perf.scenario_phase == 3 && el >= 3.6 {
                        self.perf.scenario_phase = 4;
                        self.request_close(ctx, work, "perf_anim");
                    } else if el >= 5.5 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                "drag" => {
                    if self.perf.scenario_phase == 0 && el >= 0.4 {
                        self.perf.scenario_phase = 1;
                        self.dragging_free = true;
                        self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                        ctx.request_repaint();
                    } else if self.perf.scenario_phase == 1 && el >= 3.8 {
                        self.perf.scenario_phase = 2;
                        // Release! Should spring back to dock and return to idle immediately
                    } else if el >= 6.5 {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                _ => {}
            }
        }

        // Per-second --perf logger
        if self.perf.enabled {
            let u_us = update_t0.elapsed().as_micros() as u64;
            self.perf.frames += 1;
            self.perf.update_us_sum += u_us;
            self.perf.update_us_max = self.perf.update_us_max.max(u_us);

            let win_elapsed = self.perf.window_start.elapsed();
            if win_elapsed >= Duration::from_secs(1) {
                let secs = win_elapsed.as_secs_f64();
                let proc_us = current_process_cpu_us();
                let ui_us = current_thread_cpu_us();
                let telem_us = self.telemetry.thread_cpu_us.load(Ordering::Relaxed);
                let watcher_us = self.watcher_cpu_us.load(Ordering::Relaxed);
                let icon_us = self.icon_loader.thread_cpu_us.load(Ordering::Relaxed);

                let d_proc = proc_us.saturating_sub(self.perf.prev_proc_us) as f64;
                let d_ui = ui_us.saturating_sub(self.perf.prev_ui_us) as f64;
                let d_telem = telem_us.saturating_sub(self.perf.prev_telem_us) as f64;
                let d_watch = watcher_us.saturating_sub(self.perf.prev_watcher_us) as f64;
                let d_icon = icon_us.saturating_sub(self.perf.prev_icon_us) as f64;

                let cores = std::thread::available_parallelism()
                    .map(|n| n.get() as f64)
                    .unwrap_or(4.0);
                let total_cpu_pct = (d_proc / (secs * 1_000_000.0 * cores)) * 100.0;
                let one_core_pct = (d_proc / (secs * 1_000_000.0)) * 100.0;
                let fps = self.perf.frames as f64 / secs;
                let avg_ms = if self.perf.frames > 0 {
                    (self.perf.update_us_sum as f64 / self.perf.frames as f64) / 1000.0
                } else {
                    0.0
                };
                let max_ms = self.perf.update_us_max as f64 / 1000.0;
                let sample_ms =
                    self.telemetry.last_sample_us.load(Ordering::Relaxed) as f64 / 1000.0;
                let pdh_ms = self.telemetry.last_pdh_us.load(Ordering::Relaxed) as f64 / 1000.0;
                let net_ms = self.telemetry.last_net_us.load(Ordering::Relaxed) as f64 / 1000.0;

                let line = format!(
                    "PERF fps={:.1} upd_avg={:.2}ms upd_max={:.2}ms repaints={} vp_cmds={} total_cpu={:.2}% one_core={:.2}% ui={:.1}ms telem={:.1}ms(sample={:.2}ms pdh={:.2}ms net={:.2}ms) watch={:.1}ms icon={:.1}ms",
                    fps,
                    avg_ms,
                    max_ms,
                    self.perf.repaint_calls,
                    self.perf.vp_cmds,
                    total_cpu_pct,
                    one_core_pct,
                    d_ui / 1000.0,
                    d_telem / 1000.0,
                    sample_ms,
                    pdh_ms,
                    net_ms,
                    d_watch / 1000.0,
                    d_icon / 1000.0,
                );
                eprintln!("{}", line);
                self.perf.lines.push(line);
                self.perf.flush_to_disk();

                self.perf.window_start = Instant::now();
                self.perf.frames = 0;
                self.perf.update_us_sum = 0;
                self.perf.update_us_max = 0;
                self.perf.repaint_calls = 0;
                self.perf.vp_cmds = 0;
                self.perf.prev_proc_us = proc_us;
                self.perf.prev_ui_us = ui_us;
                self.perf.prev_telem_us = telem_us;
                self.perf.prev_watcher_us = watcher_us;
                self.perf.prev_icon_us = icon_us;
            }
        }
    }
}

/// Render the drag guides, gooey neck, ripples, and moving collapsed pill inside the
/// separate pre-sized full-screen transparent overlay viewport (`notch_drag_overlay`).
/// While idle (`shared.frame` is `None`), this viewport stays `visible: false` and is never repainted.
fn render_drag_overlay(
    ctx: &egui::Context,
    shared: &Arc<Mutex<DragOverlayShared>>,
    painted: &Arc<AtomicBool>,
) {
    let Ok(mut guard) = shared.lock() else {
        return;
    };
    let Some(frame) = guard.frame.clone() else {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |_ui| {});
        return;
    };

    let ov_off = frame.work.min.to_vec2();
    let local_work = frame.work.translate(-ov_off);
    let blob_rect = frame.blob_screen.translate(-ov_off);
    let shell_pts: Vec<Pos2> = frame.shell_screen_pts.iter().map(|&p| p - ov_off).collect();
    let fixed_pill_rect = frame.fixed_pill_screen.translate(-ov_off);

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let p = ui.painter();
            if frame.show_drag_guides && frame.drag_guide_alpha > 0.005 {
                let ghost_local = frame.ghost_screen.map(|r| r.translate(-ov_off));
                draw_drag_guides(
                    p,
                    local_work,
                    blob_rect,
                    frame.active_snap,
                    ghost_local,
                    &frame.readout,
                    frame.drag_guide_alpha,
                    frame.guide_intensity,
                    frame.win_anim_enabled,
                    frame.elapsed_total,
                    &frame.pal,
                );
            }
            if frame.dragging_free {
                if let Some(out_cur) = frame.cursor_outside_work {
                    draw_offscreen_chevron(
                        p,
                        local_work,
                        out_cur - ov_off,
                        &frame.pal,
                        frame.drag_guide_alpha.max(0.85),
                    );
                }
            }
            if let Some(ref neck) = frame.neck_screen_poly {
                let neck_local: Vec<Pos2> = neck.iter().map(|&pt| pt - ov_off).collect();
                p.add(Shape::convex_polygon(
                    neck_local,
                    frame.pal.bg_window,
                    Stroke::NONE,
                ));
            }
            p.add(Shape::convex_polygon(
                shell_pts.clone(),
                frame.pal.bg_window,
                Stroke::NONE,
            ));
            draw_free_contour_stroke(
                p,
                &shell_pts,
                blob_rect,
                frame.anchor_edge,
                Stroke::new(1.0_f32, frame.border_col),
            );
            if frame.anchor_edge != Some(DockEdge::Top) {
                let hl_inset = frame.corner_r.min(blob_rect.width() * 0.3);
                p.line_segment(
                    [
                        Pos2::new(blob_rect.left() + hl_inset, blob_rect.top() + 1.0),
                        Pos2::new(blob_rect.right() - hl_inset, blob_rect.top() + 1.0),
                    ],
                    Stroke::new(1.0_f32, frame.pal.top_highlight(0.8)),
                );
            }
            for rip in &frame.ripples {
                let a = rip.alpha();
                if a > 0.01 {
                    p.circle_stroke(
                        rip.center - ov_off,
                        rip.radius,
                        Stroke::new(1.6_f32, with_alpha(frame.pal.accent, a)),
                    );
                }
            }
            if frame.pill_alpha > 0.01 {
                let pill_painter = p.with_clip_rect(blob_rect.shrink(2.0));
                draw_collapsed_pill_cached(
                    &pill_painter,
                    &mut guard.pill_cache,
                    fixed_pill_rect,
                    frame.active_edge,
                    &frame.snap,
                    &frame.pill_metrics,
                    frame.dot_color,
                    &frame.pal,
                    frame.pill_alpha,
                );
            }
        });

    painted.store(true, Ordering::Release);
}

trait SpringTargetPos {
    fn target_pos(&self, y: &Spring) -> Pos2;
}
impl SpringTargetPos for Spring {
    fn target_pos(&self, y: &Spring) -> Pos2 {
        Pos2::new(self.target, y.target)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_collapsed_pill_cached(
    painter: &egui::Painter,
    cache: &mut PillGalleyCache,
    rect: Rect,
    edge: DockEdge,
    snap: &telemetry::TelemetrySnapshot,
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

fn draw_tonal_card(painter: &egui::Painter, rect: Rect, pal: &Palette, alpha: f32) {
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

impl NotchApp {
    #[allow(clippy::too_many_arguments)]
    fn render_telemetry(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        width: f32,
        snap: &telemetry::TelemetrySnapshot,
        cpu_history: &VecDeque<f32>,
        pal: &Palette,
        anim_t: f32,
    ) {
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
                &mut self.chart_cache,
                self.cached_telem_version,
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
        let has_gpu = snap.gpu_percent.is_some()
            || snap.gpu_vram_used_mb.is_some()
            || snap.gpu_temp_c.is_some();
        let bars_h = 130.0
            + if has_gpu { 34.0 } else { 0.0 }
            + if snap.battery.is_some() { 34.0 } else { 0.0 };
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

            draw_gradient_bar_row(
                ui.painter(),
                Pos2::new(list_rect.left() + CARD_PAD, y),
                row_w,
                "STORAGE C:",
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
        let ql_rows = quick_launch_rows(self.cfg.shortcuts.len());
        let ql_h =
            CARD_PAD * 2.0 + 18.0 + (ql_rows as f32) * QL_TILE_SIZE + ((ql_rows - 1) as f32) * 8.0;
        let (ql_rect, _) = ui.allocate_exact_size(Vec2::new(width, ql_h), Sense::hover());

        if ql_a > 0.01 {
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
                if self.cfg.shortcuts.is_empty() {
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
            let count = self.cfg.shortcuts.len().min(QL_MAX_SHORTCUTS);

            for idx in 0..count {
                let sc_name = self.cfg.shortcuts[idx].name.clone();
                let sc_path = self.cfg.shortcuts[idx].path.clone();

                if !self.icon_cache.contains_key(&sc_path) {
                    self.icon_cache.insert(sc_path.clone(), CachedIcon::Loading);
                    self.icon_loader.request(sc_path.clone());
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

                let hover_t = ctx.animate_bool_with_time(
                    ui.id().with(("sc_hover", idx)),
                    resp.hovered(),
                    0.14,
                );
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

                match self.icon_cache.get(&sc_path) {
                    Some(CachedIcon::Loaded(tex)) => {
                        let icon_rect = Rect::from_center_size(
                            draw_rect.center(),
                            Vec2::splat(QL_ICON_SIZE * scale),
                        );
                        ui.painter().image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                (255.0 * ql_a).round() as u8,
                            ),
                        );
                    }
                    _ => {
                        let badge_rect = Rect::from_center_size(
                            draw_rect.center(),
                            Vec2::splat(QL_ICON_SIZE * scale),
                        );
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
                    if self.cfg.physics_enabled {
                        self.ripples.push(Ripple::new(
                            base_rect.center() + self.win_rect.min.to_vec2(),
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
                let removed = self.cfg.shortcuts.remove(i);
                if !self.cfg.shortcuts.iter().any(|s| s.path == removed.path) {
                    self.icon_cache.remove(&removed.path);
                }
                save_config(&self.cfg);
            }

            if self.cfg.shortcuts.len() < QL_MAX_SHORTCUTS {
                let idx = self.cfg.shortcuts.len();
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

                let hover_t = ctx.animate_bool_with_time(
                    ui.id().with("add_sc_hover"),
                    add_resp.hovered(),
                    0.14,
                );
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
                    self.dialog_open = true;
                    if let Some(sc) = pick_app_file() {
                        self.cfg.shortcuts.push(sc);
                        save_config(&self.cfg);
                    }
                    self.dialog_open = false;
                }
            }
        }
    }

    fn render_settings(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        width: f32,
        work: Rect,
        pal: &Palette,
        anim_t: f32,
    ) {
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                self.render_settings_body(ui, ctx, width, work, pal, anim_t);
            });
    }

    fn render_settings_body(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        width: f32,
        work: Rect,
        pal: &Palette,
        anim_t: f32,
    ) {
        let stag = |start: f32, end: f32| -> (f32, f32) {
            let a = smoothstep(start, end, anim_t);
            (a, (1.0 - a) * 6.0)
        };

        // === 1. APPEARANCE CARD ===
        let (app_a, app_slide) = stag(0.22, 0.64);
        let theme_h = if self.cfg.theme_mode == ThemeMode::Custom {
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
            let active_idx = match self.cfg.theme_mode {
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
                self.cfg.theme_mode = match picked {
                    0 => ThemeMode::Dark,
                    1 => ThemeMode::Light,
                    _ => ThemeMode::Custom,
                };
                save_config(&self.cfg);
            }

            if self.cfg.theme_mode == ThemeMode::Custom {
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
                        &mut self.cfg.custom_bg,
                        pal,
                        app_a,
                        "custom_bg_pick",
                    ) {
                        save_config(&self.cfg);
                    }
                    ui.add_space(16.0);
                    if draw_circle_color_picker(
                        ui,
                        "Accent",
                        &mut self.cfg.custom_accent,
                        pal,
                        app_a,
                        "custom_acc_pick",
                    ) {
                        save_config(&self.cfg);
                    }
                });

                sub.add_space(12.0);
                sub.label(
                    egui::RichText::new("PRESETS")
                        .font(FontId::new(10.0, font_semibold()))
                        .color(with_alpha(pal.text_muted, app_a)),
                );
                sub.add_space(6.0);

                let presets: [(&str, [u8; 3], [u8; 3]); 5] = [
                    ("Nocturne", [0x11, 0x14, 0x1C], [0x38, 0xBD, 0xF8]),
                    ("Warm Ink", [0x16, 0x15, 0x13], [0xE5, 0xA0, 0x4D]),
                    ("Forest", [0x11, 0x18, 0x15], [0x4C, 0xC3, 0x8A]),
                    ("Paper", [0xF7, 0xF4, 0xEE], [0xC2, 0x5E, 0x28]),
                    ("Ice", [0xF3, 0xF6, 0xFA], [0x02, 0x84, 0xC7]),
                ];
                sub.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (name, bg, acc) in presets.iter() {
                        let selected = self.cfg.custom_bg == *bg && self.cfg.custom_accent == *acc;
                        let (sw_rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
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
                            self.cfg.custom_bg = *bg;
                            self.cfg.custom_accent = *acc;
                            save_config(&self.cfg);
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
            let has_bat = self.cached_telemetry.latest.battery.is_some();

            let mut metrics_changed = false;
            let row1: [(&str, &str, bool); 4] = [
                ("CPU %", "pm_cpu", self.cfg.pill_metrics.cpu_percent),
                ("Temp °C", "pm_tmp", self.cfg.pill_metrics.temp_c),
                ("GHz", "pm_ghz", self.cfg.pill_metrics.cpu_ghz),
                ("RAM", "pm_ram", self.cfg.pill_metrics.ram),
            ];
            for (i, (label, id, on)) in row1.into_iter().enumerate() {
                let cr = Rect::from_min_size(
                    Pos2::new(pm_rect.left() + CARD_PAD + (i as f32) * (r1_w + gap), r1_y),
                    Vec2::new(r1_w, chip_h),
                );
                let locked = on && !self.cfg.pill_metrics.can_toggle_off(on);
                if draw_metric_toggle_chip(ui, cr, label, on, locked, pal, pm_a, id) && !locked {
                    match i {
                        0 => self.cfg.pill_metrics.cpu_percent = !on,
                        1 => self.cfg.pill_metrics.temp_c = !on,
                        2 => self.cfg.pill_metrics.cpu_ghz = !on,
                        _ => self.cfg.pill_metrics.ram = !on,
                    }
                    metrics_changed = true;
                }
            }

            let r2_w = (inner_w - gap * 2.0) / 3.0;
            let bat_label = if has_bat { "Battery" } else { "Battery (—)" };
            let row2: [(&str, &str, bool); 3] = [
                ("GPU %", "pm_gpu", self.cfg.pill_metrics.gpu_percent),
                ("Net", "pm_net", self.cfg.pill_metrics.net),
                (bat_label, "pm_bat", self.cfg.pill_metrics.battery),
            ];
            for (i, (label, id, on)) in row2.into_iter().enumerate() {
                let cr = Rect::from_min_size(
                    Pos2::new(pm_rect.left() + CARD_PAD + (i as f32) * (r2_w + gap), r2_y),
                    Vec2::new(r2_w, chip_h),
                );
                let locked = on && !self.cfg.pill_metrics.can_toggle_off(on);
                let dim = if i == 2 && !has_bat && !on { 0.65 } else { 1.0 };
                if draw_metric_toggle_chip(ui, cr, label, on, locked, pal, pm_a * dim, id)
                    && !locked
                {
                    match i {
                        0 => self.cfg.pill_metrics.gpu_percent = !on,
                        1 => self.cfg.pill_metrics.net = !on,
                        _ => self.cfg.pill_metrics.battery = !on,
                    }
                    metrics_changed = true;
                }
            }

            if metrics_changed {
                self.cfg.pill_metrics.ensure_at_least_one();
                save_config(&self.cfg);
                self.pill_cache.key.clear();
                if let Ok(mut st) = self.shared.0.lock() {
                    st.pill_metrics = self.cfg.pill_metrics;
                    st.last_pill_key =
                        pill_readout_key(&self.cached_telemetry.latest, &self.cfg.pill_metrics);
                }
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
                self.cfg.physics_enabled,
                pal,
                mot_a,
                "toggle_physics",
            ) {
                self.cfg.physics_enabled = !self.cfg.physics_enabled;
                save_config(&self.cfg);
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
            let mon_count = self.monitors.len();
            let active_mon_idx = self
                .monitors
                .iter()
                .position(|m| m.id == self.active_monitor_id)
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
                let labels_owned: Vec<String> = self
                    .monitors
                    .iter()
                    .map(|m| m.short_label.clone())
                    .collect();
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
                    if let Some(m) = self.monitors.get(picked).cloned() {
                        self.move_to_monitor(ctx, m.id, m.is_primary);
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
                    if let Some(m) = self.monitors.get(ni).cloned() {
                        self.move_to_monitor(ctx, m.id, m.is_primary);
                    }
                } else if nr.clicked() {
                    let ni = (active_mon_idx + 1) % mon_count;
                    if let Some(m) = self.monitors.get(ni).cloned() {
                        self.move_to_monitor(ctx, m.id, m.is_primary);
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
                self.cfg.show_drag_guides,
                pal,
                gd_a,
                "toggle_drag_guides",
            ) {
                self.cfg.show_drag_guides = !self.cfg.show_drag_guides;
                save_config(&self.cfg);
            }

            let int_track = Rect::from_min_size(
                Pos2::new(gd_rect.left() + CARD_PAD, gd_rect.top() + 100.0),
                Vec2::new(gd_rect.width() - CARD_PAD * 2.0, 28.0),
            );
            let int_idx = match self.cfg.guide_intensity {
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
                gd_a * if self.cfg.show_drag_guides { 1.0 } else { 0.45 },
                "guide_int_seg",
            ) {
                self.cfg.guide_intensity = match picked {
                    0 => GuideIntensity::Subtle,
                    _ => GuideIntensity::Normal,
                };
                save_config(&self.cfg);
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
                self.reset_position_to_top_center(ctx, work);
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
            if draw_animated_toggle_row(
                ui,
                ctx,
                row1,
                "Run on Windows startup",
                self.startup_enabled,
                pal,
                sys_a,
                "toggle_startup",
            ) {
                let next = !self.startup_enabled;
                if set_startup_enabled(next) {
                    self.startup_enabled = next;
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
                self.desktop_icon_enabled,
                pal,
                sys_a,
                "toggle_desktop",
            ) {
                let next = !self.desktop_icon_enabled;
                if set_desktop_shortcut(next) {
                    self.desktop_icon_enabled = next;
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
                self.cfg.auto_hide_fullscreen,
                pal,
                sys_a,
                "toggle_autohide_fs",
            ) {
                self.cfg.auto_hide_fullscreen = !self.cfg.auto_hide_fullscreen;
                save_config(&self.cfg);
                if let Ok(mut st) = self.shared.0.lock() {
                    st.auto_hide_fullscreen = self.cfg.auto_hide_fullscreen;
                    if !self.cfg.auto_hide_fullscreen {
                        st.fullscreen_active = false;
                    }
                }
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
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_segmented_control(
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
fn draw_circle_icon_btn<F>(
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

fn draw_circle_color_picker(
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
fn draw_animated_toggle_row(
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
fn draw_metric_toggle_chip(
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
fn draw_ring_gauge(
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

fn draw_dashed_hline(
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
fn draw_cpu_chart(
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

#[allow(clippy::too_many_arguments)]
fn draw_gradient_bar_row(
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

fn draw_metric_chip<F>(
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

fn draw_dashed_rounded_rect(painter: &egui::Painter, rect: Rect, radius: f32, stroke: Stroke) {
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
fn draw_free_contour_stroke(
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
fn draw_drag_guides(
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
fn draw_offscreen_chevron(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_backward_compatibility() {
        // Legacy configs with removed "idle_motion" field must still load without error,
        // and re-saving must stop writing "idle_motion".
        let old_json = r#"{
            "theme_mode": "Dark",
            "custom_bg": [20, 20, 21],
            "custom_accent": [56, 189, 248],
            "idle_motion": "Playful",
            "shortcuts": [{"name": "Notepad", "path": "C:\\Windows\\notepad.exe"}]
        }"#;
        let parsed: AppConfig = serde_json::from_str(old_json).expect("old config should parse");
        assert_eq!(parsed.dock_edge, DockEdge::Top);
        assert!((parsed.dock_ratio - 0.5).abs() < 0.001);
        assert!(parsed.physics_enabled);
        assert!(parsed.show_drag_guides);
        assert_eq!(parsed.guide_intensity, GuideIntensity::Normal);
        assert!(!parsed.allow_floating);
        assert!(parsed.monitor_id.is_none());
        assert!(parsed.auto_hide_fullscreen);
        assert_eq!(parsed.pill_metrics, PillMetrics::default());
        assert_eq!(parsed.shortcuts.len(), 1);

        let reserialized = serde_json::to_string(&parsed).expect("config should serialize");
        assert!(
            !reserialized.contains("idle_motion"),
            "idle_motion must not be written anymore: {}",
            reserialized
        );
    }

    #[test]
    fn pill_metrics_all_false_falls_back_to_cpu() {
        let json = r#"{
            "theme_mode": "Dark",
            "custom_bg": [20, 20, 21],
            "custom_accent": [56, 189, 248],
            "shortcuts": [],
            "pill_metrics": {
                "cpu_percent": false,
                "cpu_ghz": false,
                "temp_c": false,
                "ram": false,
                "gpu_percent": false,
                "net": false,
                "battery": false
            }
        }"#;
        let mut parsed: AppConfig = serde_json::from_str(json).expect("config should parse");
        parsed.pill_metrics.ensure_at_least_one();
        assert_eq!(parsed.pill_metrics.enabled_count(), 1);
        assert!(parsed.pill_metrics.cpu_percent);
        assert!(!parsed.pill_metrics.can_toggle_off(true));
        assert!(parsed.pill_metrics.can_toggle_off(false));
    }

    #[test]
    fn pill_metrics_sizing_and_min_win_floor() {
        let def = PillMetrics::default();
        assert_eq!(
            collapsed_size(DockEdge::Top, &def, true),
            Vec2::new(276.0, 32.0)
        );
        assert_eq!(
            collapsed_size(DockEdge::Left, &def, true),
            Vec2::new(56.0, 168.0)
        );

        // Single metric shrinks pill width, but window preserves MIN_WIN_W (144px) for Right-edge docking
        let single = PillMetrics {
            cpu_percent: true,
            cpu_ghz: false,
            temp_c: false,
            ram: false,
            gpu_percent: false,
            net: false,
            battery: false,
        };
        let sz_h = collapsed_size(DockEdge::Top, &single, false);
        assert!(sz_h.x < MIN_WIN_W);
        let sz_v = collapsed_size(DockEdge::Right, &single, false);
        assert_eq!(sz_v, Vec2::new(VERT_PILL_W, 29.0 + 33.0 + 7.0));

        let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
        let right_win = compact_dock_window_rect(work, DockEdge::Right, 0.5, sz_v, 0.0);
        assert!(right_win.width() >= MIN_WIN_W);
        assert!((right_win.right() - work.right()).abs() < 0.01);

        let top_win = compact_dock_window_rect(work, DockEdge::Top, 0.5, sz_h, 0.0);
        assert!(top_win.width() >= MIN_WIN_W);

        // Battery-only on a desktop without battery falls back to CPU % (never blank)
        let bat_only = PillMetrics {
            cpu_percent: false,
            cpu_ghz: false,
            temp_c: false,
            ram: false,
            gpu_percent: false,
            net: false,
            battery: true,
        };
        let eff_no_bat = effective_pill_metrics(&bat_only, false);
        assert!(eff_no_bat.cpu_percent && !eff_no_bat.battery);
        let eff_with_bat = effective_pill_metrics(&bat_only, true);
        assert!(!eff_with_bat.cpu_percent && eff_with_bat.battery);

        // Adding GPU + Net + Battery expands both orientations
        let all = PillMetrics {
            cpu_percent: true,
            cpu_ghz: true,
            temp_c: true,
            ram: true,
            gpu_percent: true,
            net: true,
            battery: true,
        };
        assert!(collapsed_size(DockEdge::Top, &all, true).x > 276.0);
        assert_eq!(
            collapsed_size(DockEdge::Left, &all, true).y,
            29.0 + 8.0 * 33.0 + 7.0
        );
    }

    #[test]
    fn extract_icon_from_exe() {
        let notepad = windows_root_dir().join("notepad.exe");
        let icon = icons::extract_icon_rgba(&notepad.to_string_lossy())
            .expect("system notepad.exe should yield an icon");
        assert!(icon.width >= 32 && icon.height >= 32);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
    }

    #[test]
    fn extract_icon_fallback_on_missing_file() {
        let missing = std::env::temp_dir().join("notchelemetry_definitely_missing_12345.xyz");
        let icon = icons::extract_icon_rgba(&missing.to_string_lossy());
        assert!(icon.is_none());
    }

    #[test]
    fn extract_icon_from_lnk_shortcut() {
        let temp_lnk = std::env::temp_dir().join("notchelemetry_test_notepad.lnk");
        let target = windows_root_dir().join("notepad.exe");
        let script = format!(
            "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{}'); $s.TargetPath = '{}'; $s.Save()",
            temp_lnk.display(),
            target.display()
        );
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .status()
            .expect("powershell should run");
        assert!(status.success());

        let icon = icons::extract_icon_rgba(&temp_lnk.to_string_lossy())
            .expect(".lnk shortcut should yield target icon");
        assert!(icon.width >= 32 && icon.height >= 32);
        assert!(icon.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
        let _ = std::fs::remove_file(temp_lnk);
    }

    #[test]
    fn demo_shortcuts_use_system_apps_only() {
        let shortcuts = demo_shortcuts();
        assert!(!shortcuts.is_empty(), "system Windows apps should exist");
        let win_root = windows_root_dir().to_string_lossy().to_ascii_lowercase();
        for sc in &shortcuts {
            assert!(
                sc.path.to_ascii_lowercase().starts_with(&win_root),
                "demo shortcut must live under SystemRoot: {}",
                sc.path
            );
        }
    }

    #[test]
    fn palette_themes_have_valid_tonal_contrast() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let cfg = AppConfig {
                theme_mode: mode,
                ..Default::default()
            };
            let pal = Palette::from_config(&cfg);
            assert_ne!(pal.bg_window, pal.bg_card);
        }
        let c_dark = Palette::from_config(&AppConfig {
            theme_mode: ThemeMode::Custom,
            custom_bg: [0x11, 0x14, 0x1C],
            custom_accent: [0x38, 0xBD, 0xF8],
            ..Default::default()
        });
        assert!(c_dark.is_dark);
        assert_ne!(c_dark.bg_window, c_dark.bg_card);

        let c_light = Palette::from_config(&AppConfig {
            theme_mode: ThemeMode::Custom,
            custom_bg: [0xFF, 0xFF, 0xFF],
            custom_accent: [0x02, 0x84, 0xC7],
            ..Default::default()
        });
        assert!(!c_light.is_dark);
        assert_ne!(c_light.bg_window, c_light.bg_card);
    }

    #[test]
    fn spring_open_close_crossfade_never_empty() {
        let mut open_s = Spring::with_ratio(0.0, 240.0, 0.68);
        open_s.target = 1.0;
        let mut open_frames = 0usize;
        for _ in 0..120 {
            open_s.step(1.0 / 60.0);
            let t = open_s.pos.clamp(0.0, 1.0);
            let p_a = pill_alpha_for_t(t);
            let h_a = smoothstep(0.15, 0.55, t);
            assert!(p_a + h_a >= 0.25, "empty box on open at t={}", t);
            if !open_s.is_settled() {
                open_frames += 1;
            }
        }
        assert!(
            open_frames >= 20,
            "open should span 20+ frames: {}",
            open_frames
        );

        open_s.set_params_ratio(320.0, 0.72);
        open_s.target = 0.0;
        let mut close_frames = 0usize;
        for _ in 0..120 {
            open_s.step(1.0 / 60.0);
            let t = open_s.pos.clamp(0.0, 1.0);
            let p_a = pill_alpha_for_t(t);
            let h_a = smoothstep(0.15, 0.55, t);
            assert!(p_a + h_a >= 0.25, "empty box on close at t={}", t);
            if !open_s.is_settled() {
                close_frames += 1;
            }
        }
        assert!(
            close_frames >= 18,
            "close should span 18+ frames: {}",
            close_frames
        );
    }
}
