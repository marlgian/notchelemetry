#[cfg(target_os = "windows")]
use crate::app::diagnostics::demo_shortcuts;
use crate::config::{AppConfig, DockEdge, GuideIntensity, Palette, PillMetrics, ThemeMode};
use crate::icons;
use crate::physics::Spring;
#[cfg(target_os = "windows")]
use crate::platform::windows_root_dir;
use crate::ui::metrics::effective_pill_metrics;
use crate::ui::{pill_alpha_for_t, smoothstep};
use crate::window::docking::{collapsed_size, compact_dock_window_rect, MIN_WIN_W, VERT_PILL_W};
use eframe::egui::{Pos2, Rect, Vec2};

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

#[cfg(target_os = "windows")]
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

#[cfg(target_os = "windows")]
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

#[cfg(target_os = "windows")]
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
