use crate::app::state::NotchApp;
use crate::config::{AppConfig, AppShortcut, DockEdge, ThemeMode};
#[cfg(target_os = "windows")]
use crate::platform::windows_root_dir;
use crate::platform::{current_process_cpu_us, set_cursor_physical};
use crate::telemetry::{self, current_thread_cpu_us};
use eframe::egui::{self, Rect, ViewportCommand};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub(super) struct SelfTestState {
    pub(super) phase: u8, // 0: wait, 1: open, 2: wait open, 3: close via collapse, 4: wait closed, 5: reopen, 6: close via outside dismiss, 7: done
    pub(super) phase_start: Instant,
}

pub(super) struct PerfMonitor {
    pub(super) enabled: bool,
    pub(super) window_start: Instant,
    pub(super) frames: u32,
    pub(super) update_us_sum: u64,
    pub(super) update_us_max: u64,
    pub(super) repaint_calls: u32,
    pub(super) vp_cmds: u32,
    pub(super) prev_proc_us: u64,
    pub(super) prev_ui_us: u64,
    pub(super) prev_telem_us: u64,
    pub(super) prev_watcher_us: u64,
    pub(super) prev_icon_us: u64,
    pub(super) lines: Vec<String>,
    pub(super) scenario: Option<String>,
    pub(super) scenario_start: Instant,
    pub(super) scenario_phase: u8,
}

impl PerfMonitor {
    pub(super) fn new(enabled: bool, gl_info: &str, scenario: Option<String>) -> Self {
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

    pub(super) fn flush_to_disk(&self) {
        if self.enabled && !self.lines.is_empty() {
            let p = std::env::temp_dir().join("notchelemetry_perf.log");
            let _ = std::fs::write(p, self.lines.join("\n"));
        }
    }
}

/// Neutral built-in Windows apps for `--demo` mode (resolved via `%SystemRoot%`, zero user apps).
#[cfg(target_os = "windows")]
pub(crate) fn demo_shortcuts() -> Vec<AppShortcut> {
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

/// Discovered desktop apps for `--demo` mode on Linux (from standard XDG `.desktop` directories).
#[cfg(target_os = "linux")]
pub(crate) fn demo_shortcuts() -> Vec<AppShortcut> {
    crate::config::desktop::demo_desktop_shortcuts()
}

/// Clearly synthetic telemetry used ONLY when `--demo-fixed` is passed (for reproducible docs captures).
pub(super) fn synthetic_demo_telemetry() -> telemetry::TelemetryState {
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

pub(crate) fn apply_capture_scenario_config(cfg: &mut AppConfig, scenario: &str) {
    match scenario {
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

fn write_capture_rect(r: Rect, ppp: f32) {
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

fn write_capture_ready() {
    let p = std::env::temp_dir().join("notchelemetry_capture_rect.txt");
    let _ = std::fs::write(p, "READY");
}

impl NotchApp {
    /// Automated acceptance self-test (only when NOTCH_ANIM_SELFTEST=1)
    pub(super) fn update_selftest(&mut self, ctx: &egui::Context, work: Rect, now: Instant) {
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
    }

    /// Automated clean capture driver (--capture-scenario=<name>) for reproducible docs screenshots/GIFs
    pub(super) fn update_capture_scenario(
        &mut self,
        ctx: &egui::Context,
        work: Rect,
        raw_blob_screen: Rect,
        ppp: f32,
    ) {
        if let Some(sc) = self.capture_scenario.clone() {
            let el = self.capture_start.elapsed().as_secs_f32();
            match sc.as_str() {
                "pill-top" | "pill-bottom" | "pill-left" | "pill-right" | "hero-collapsed-top" => {
                    if !self.capture_rect_written && el >= 0.35 {
                        self.capture_rect_written = true;
                        write_capture_rect(raw_blob_screen, ppp);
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
                            write_capture_rect(raw_blob_screen, ppp);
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
                        self.apply_window_rect(ctx, work);
                        ctx.request_repaint();
                    } else if self.capture_phase == 1 && el >= 1.1 && !self.capture_rect_written {
                        self.capture_rect_written = true;
                        write_capture_rect(work, ppp);
                    }
                }
                "hero-anim" => {
                    if !self.capture_rect_written && el >= 0.10 {
                        self.capture_rect_written = true;
                        write_capture_ready();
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
                        write_capture_ready();
                    }
                    if self.capture_phase == 0 && el >= 0.55 {
                        self.capture_phase = 1;
                        self.dragging_free = true;
                        self.prev_dock_before_drag = (self.cfg.dock_edge, self.cfg.dock_ratio);
                        self.apply_window_rect(ctx, work);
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
    }

    /// Optional automated perf scenario driver (NOTCH_PERF_SCENARIO)
    pub(super) fn update_perf_scenario(&mut self, ctx: &egui::Context, work: Rect, ppp: f32) {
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
                        set_cursor_physical(cx, cy);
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
                        set_cursor_physical(cx, cy);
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
                        self.apply_window_rect(ctx, work);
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
    }

    /// Per-second --perf logger
    pub(super) fn log_perf_tick(&mut self, update_t0: Instant) {
        if !self.perf.enabled {
            return;
        }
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
            let sample_ms = self.telemetry.last_sample_us.load(Ordering::Relaxed) as f64 / 1000.0;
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
