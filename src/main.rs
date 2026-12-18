#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod config;
mod icons;
mod monitor;
mod physics;
mod platform;
mod telemetry;
mod ui;
mod window;

#[cfg(test)]
mod tests;

use app::diagnostics::{apply_capture_scenario_config, demo_shortcuts};
use app::NotchApp;
use config::{load_config, set_config_dir_override, AppConfig};
use eframe::egui;
use monitor::{enumerate_monitors, resolve_monitor};
use ui::themes::{configure_fonts, configure_style};
use window::{collapsed_size, compact_dock_window_rect};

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
        apply_capture_scenario_config(&mut cfg, sc);
    }

    let debug_anim = args.iter().any(|a| a == "--debug-anim")
        || std::env::var_os("NOTCH_DEBUG_ANIM").is_some()
        || std::env::var_os("NOTCH_ANIM_SELFTEST").is_some();
    let perf_enabled =
        args.iter().any(|a| a == "--perf") || std::env::var_os("NOTCH_PERF").is_some();
    let perf_scenario = std::env::var("NOTCH_PERF_SCENARIO").ok();

    let monitors = enumerate_monitors();
    let init_mon = resolve_monitor(&monitors, cfg.monitor_id.as_deref());
    #[cfg(target_os = "linux")]
    let init_ppp = init_mon.scale.max(1.0);
    #[cfg(not(target_os = "linux"))]
    let init_ppp = 1.0;
    let work = init_mon.work_rect_for_ppp(init_ppp);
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

    // On Linux X11, mark the window as a DOCK before mapping (ignored by egui-winit on Wayland).
    // `override_redirect` stays disabled; `configure_x11_overlay_window` writes `_NET_WM_STATE`
    // (including `_NET_WM_STATE_ABOVE`) pre-map and reapplies it via ClientMessage after mapping.
    #[cfg(target_os = "linux")]
    let viewport = viewport.with_window_type(egui::X11WindowType::Dock);

    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        // Prevent restoring persisted window geometry over docked placement if `persistence` is ever enabled.
        #[cfg(target_os = "linux")]
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "NOTCHelemetry",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "linux")]
            if let Some(win_id) = platform::extract_x11_window_id(cc) {
                let _ = platform::configure_x11_overlay_window(win_id);
            }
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
