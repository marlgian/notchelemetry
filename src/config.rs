use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, ShellExecuteW, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
    Custom,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppShortcut {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GuideIntensity {
    Subtle,
    #[default]
    Normal,
}

fn default_dock_ratio() -> f32 {
    0.5
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PillMetrics {
    #[serde(default = "default_true")]
    pub cpu_percent: bool,
    #[serde(default = "default_true")]
    pub cpu_ghz: bool,
    #[serde(default = "default_true")]
    pub temp_c: bool,
    #[serde(default = "default_true")]
    pub ram: bool,
    #[serde(default)]
    pub gpu_percent: bool,
    #[serde(default)]
    pub net: bool,
    #[serde(default)]
    pub battery: bool,
}

impl Default for PillMetrics {
    fn default() -> Self {
        Self {
            cpu_percent: true,
            cpu_ghz: true,
            temp_c: true,
            ram: true,
            gpu_percent: false,
            net: false,
            battery: false,
        }
    }
}

impl PillMetrics {
    pub fn enabled_count(&self) -> usize {
        usize::from(self.cpu_percent)
            + usize::from(self.cpu_ghz)
            + usize::from(self.temp_c)
            + usize::from(self.ram)
            + usize::from(self.gpu_percent)
            + usize::from(self.net)
            + usize::from(self.battery)
    }

    pub fn ensure_at_least_one(&mut self) {
        if self.enabled_count() == 0 {
            self.cpu_percent = true;
        }
    }

    pub fn can_toggle_off(&self, currently_enabled: bool) -> bool {
        !currently_enabled || self.enabled_count() > 1
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub theme_mode: ThemeMode,
    pub custom_bg: [u8; 3],
    pub custom_accent: [u8; 3],
    pub shortcuts: Vec<AppShortcut>,
    #[serde(default)]
    pub dock_edge: DockEdge,
    #[serde(default = "default_dock_ratio")]
    pub dock_ratio: f32,
    #[serde(default = "default_true")]
    pub physics_enabled: bool,
    /// Hidden config flag for future floating mode (no UI exposed yet)
    #[serde(default)]
    pub allow_floating: bool,
    #[serde(default = "default_true")]
    pub show_drag_guides: bool,
    #[serde(default)]
    pub guide_intensity: GuideIntensity,
    /// Persisted docked monitor device identifier (e.g. `\\.\DISPLAY1`). `None` = primary monitor.
    #[serde(default)]
    pub monitor_id: Option<String>,
    /// Compact metrics displayed on the collapsed pill (at least 1 always enabled).
    #[serde(default)]
    pub pill_metrics: PillMetrics,
    /// Automatically hide the notch when a fullscreen app, game, or presentation is active.
    #[serde(default = "default_true")]
    pub auto_hide_fullscreen: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Dark,
            custom_bg: [0x14, 0x14, 0x15],
            custom_accent: [0x38, 0xBD, 0xF8],
            shortcuts: Vec::new(),
            dock_edge: DockEdge::Top,
            dock_ratio: 0.5,
            physics_enabled: true,
            allow_floating: false,
            show_drag_guides: true,
            guide_intensity: GuideIntensity::Normal,
            monitor_id: None,
            pill_metrics: PillMetrics::default(),
            auto_hide_fullscreen: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub is_dark: bool,
    pub bg_window: Color32,
    pub bg_card: Color32,
    pub bg_raised: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub hairline_rgb: [u8; 3],
    pub accent: Color32,
    pub semantic_ok: Color32,
    pub semantic_warn: Color32,
    pub semantic_crit: Color32,
}

fn shift_rgb(rgb: [u8; 3], delta: i16) -> Color32 {
    let r = (rgb[0] as i16 + delta).clamp(0, 255) as u8;
    let g = (rgb[1] as i16 + delta).clamp(0, 255) as u8;
    let b = (rgb[2] as i16 + delta).clamp(0, 255) as u8;
    Color32::from_rgb(r, g, b)
}

fn blend_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> Color32 {
    let r = (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8;
    let bl = (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8;
    Color32::from_rgb(r, g, bl)
}

fn relative_luminance(rgb: [u8; 3]) -> f32 {
    let lin = |c: u8| {
        let s = c as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

impl Palette {
    pub fn from_config(cfg: &AppConfig) -> Self {
        match cfg.theme_mode {
            // Calm Obsidian Dark tonal ramp
            ThemeMode::Dark => Self {
                is_dark: true,
                bg_window: Color32::from_rgb(0x11, 0x11, 0x13),
                bg_card: Color32::from_rgb(0x1A, 0x1A, 0x1E),
                bg_raised: Color32::from_rgb(0x25, 0x25, 0x2B),
                text_primary: Color32::from_rgb(0xF2, 0xF2, 0xF5),
                text_secondary: Color32::from_rgb(0xA6, 0xA6, 0xAE),
                text_muted: Color32::from_rgb(0x7E, 0x7E, 0x88),
                hairline_rgb: [0xFF, 0xFF, 0xFF],
                accent: Color32::from_rgb(0x38, 0xBD, 0xF8),
                semantic_ok: Color32::from_rgb(0x4C, 0xC3, 0x8A),
                semantic_warn: Color32::from_rgb(0xE5, 0xA0, 0x4D),
                semantic_crit: Color32::from_rgb(0xE5, 0x48, 0x4D),
            },
            // Calm Fluent Light tonal ramp
            ThemeMode::Light => Self {
                is_dark: false,
                bg_window: Color32::from_rgb(0xF3, 0xF4, 0xF6),
                bg_card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                bg_raised: Color32::from_rgb(0xE7, 0xE9, 0xEE),
                text_primary: Color32::from_rgb(0x14, 0x15, 0x18),
                text_secondary: Color32::from_rgb(0x52, 0x55, 0x5E),
                text_muted: Color32::from_rgb(0x75, 0x79, 0x84),
                hairline_rgb: [0x14, 0x15, 0x18],
                accent: Color32::from_rgb(0x02, 0x84, 0xC7),
                semantic_ok: Color32::from_rgb(0x16, 0xA3, 0x4A),
                semantic_warn: Color32::from_rgb(0xD9, 0x77, 0x06),
                semantic_crit: Color32::from_rgb(0xDC, 0x26, 0x26),
            },
            // Custom theme with automatic high-contrast complementing surfaces, highlights, and text
            ThemeMode::Custom => {
                let bg = cfg.custom_bg;
                let accent = Color32::from_rgb(
                    cfg.custom_accent[0],
                    cfg.custom_accent[1],
                    cfg.custom_accent[2],
                );
                let lum = relative_luminance(bg);
                let is_dark = lum < 0.36;
                if is_dark {
                    let text_p = blend_rgb([0xF4, 0xF4, 0xF7], bg, 0.05);
                    let text_s = blend_rgb([0xB0, 0xB0, 0xB9], bg, 0.14);
                    let text_m = blend_rgb([0x84, 0x84, 0x90], bg, 0.22);
                    Self {
                        is_dark: true,
                        bg_window: Color32::from_rgb(bg[0], bg[1], bg[2]),
                        bg_card: shift_rgb(bg, 11),
                        bg_raised: shift_rgb(bg, 22),
                        text_primary: text_p,
                        text_secondary: text_s,
                        text_muted: text_m,
                        hairline_rgb: [0xFF, 0xFF, 0xFF],
                        accent,
                        semantic_ok: Color32::from_rgb(0x4C, 0xC3, 0x8A),
                        semantic_warn: Color32::from_rgb(0xE5, 0xA0, 0x4D),
                        semantic_crit: Color32::from_rgb(0xE5, 0x48, 0x4D),
                    }
                } else {
                    let text_p = blend_rgb([0x14, 0x15, 0x18], bg, 0.05);
                    let text_s = blend_rgb([0x4E, 0x51, 0x5A], bg, 0.12);
                    let text_m = blend_rgb([0x72, 0x76, 0x80], bg, 0.16);
                    let (bg_card, bg_raised) = if lum > 0.90 {
                        (shift_rgb(bg, -7), shift_rgb(bg, -16))
                    } else {
                        (shift_rgb(bg, 14), shift_rgb(bg, -12))
                    };
                    Self {
                        is_dark: false,
                        bg_window: Color32::from_rgb(bg[0], bg[1], bg[2]),
                        bg_card,
                        bg_raised,
                        text_primary: text_p,
                        text_secondary: text_s,
                        text_muted: text_m,
                        hairline_rgb: [text_p.r(), text_p.g(), text_p.b()],
                        accent,
                        semantic_ok: Color32::from_rgb(0x16, 0xA3, 0x4A),
                        semantic_warn: Color32::from_rgb(0xD9, 0x77, 0x06),
                        semantic_crit: Color32::from_rgb(0xDC, 0x26, 0x26),
                    }
                }
            }
        }
    }

    pub fn hairline(&self, alpha: f32) -> Color32 {
        let base = if self.is_dark { 26.0 } else { 24.0 };
        let a = (base * alpha.clamp(0.0, 1.0)).round() as u8;
        Color32::from_rgba_unmultiplied(
            self.hairline_rgb[0],
            self.hairline_rgb[1],
            self.hairline_rgb[2],
            a,
        )
    }

    /// Subtle 1px top inner highlight for tonal card depth (~10% alpha on dark, ~6% on light)
    pub fn top_highlight(&self, alpha: f32) -> Color32 {
        if self.is_dark {
            let a = (25.0 * alpha.clamp(0.0, 1.0)).round() as u8;
            Color32::from_rgba_unmultiplied(255, 255, 255, a)
        } else {
            let a = (18.0 * alpha.clamp(0.0, 1.0)).round() as u8;
            Color32::from_rgba_unmultiplied(
                self.hairline_rgb[0],
                self.hairline_rgb[1],
                self.hairline_rgb[2],
                a,
            )
        }
    }

    /// Subtle hover fill for borderless buttons
    pub fn hover_fill(&self, alpha: f32) -> Color32 {
        let base = if self.is_dark { 22.0 } else { 18.0 };
        let a = (base * alpha.clamp(0.0, 1.0)).round() as u8;
        Color32::from_rgba_unmultiplied(
            self.hairline_rgb[0],
            self.hairline_rgb[1],
            self.hairline_rgb[2],
            a,
        )
    }

    /// Subtle pressed fill for borderless buttons
    pub fn pressed_fill(&self, alpha: f32) -> Color32 {
        let base = if self.is_dark { 38.0 } else { 32.0 };
        let a = (base * alpha.clamp(0.0, 1.0)).round() as u8;
        Color32::from_rgba_unmultiplied(
            self.hairline_rgb[0],
            self.hairline_rgb[1],
            self.hairline_rgb[2],
            a,
        )
    }

    pub fn gridline(&self, alpha: f32) -> Color32 {
        let a = (18.0 * alpha.clamp(0.0, 1.0)).round() as u8;
        Color32::from_rgba_unmultiplied(
            self.hairline_rgb[0],
            self.hairline_rgb[1],
            self.hairline_rgb[2],
            a,
        )
    }
}

static CONFIG_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Redirect config reads/writes to a temporary directory (used in `--demo` mode so real user config is untouched).
pub fn set_config_dir_override(dir: PathBuf) {
    let _ = CONFIG_DIR_OVERRIDE.set(dir);
}

fn config_path() -> PathBuf {
    if let Some(dir) = CONFIG_DIR_OVERRIDE.get() {
        return dir.join("config.json");
    }
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(base)
        .join("NOTCHelemetry")
        .join("config.json")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
            cfg.pill_metrics.ensure_at_least_one();
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(&path, json);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pick_app_file() -> Option<AppShortcut> {
    let mut file_buf = vec![0u16; 1024];
    let filter: Vec<u16> = "Applications (*.exe;*.lnk)\0*.exe;*.lnk\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("Add Quick Shortcut — NOTCHelemetry");

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }

    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    if path_str.is_empty() {
        return None;
    }

    let name = PathBuf::from(&path_str)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "App".to_owned());

    Some(AppShortcut {
        name,
        path: path_str,
    })
}

pub fn launch_shortcut(path: &str) {
    let verb = to_wide("open");
    let target = to_wide(path);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "NOTCHelemetry";

pub fn is_startup_enabled() -> bool {
    unsafe {
        let subkey = to_wide(RUN_KEY);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let val_name = to_wide(RUN_VALUE_NAME);
        let exists =
            RegQueryValueExW(hkey, PCWSTR(val_name.as_ptr()), None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_startup_enabled(enable: bool) -> bool {
    unsafe {
        let subkey = to_wide(RUN_KEY);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let val_name = to_wide(RUN_VALUE_NAME);
        let ok = if enable {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let wide = to_wide(&cmd);
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes)).is_ok()
            } else {
                false
            }
        } else {
            RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr())).is_ok()
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

fn desktop_lnk_path() -> PathBuf {
    let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(profile)
        .join("Desktop")
        .join("NOTCHelemetry.lnk")
}

pub fn is_desktop_shortcut_present() -> bool {
    desktop_lnk_path().exists()
}

pub fn set_desktop_shortcut(enable: bool) -> bool {
    let lnk = desktop_lnk_path();
    if !enable {
        if lnk.exists() {
            return std::fs::remove_file(&lnk).is_ok();
        }
        return true;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let work_dir = exe
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{}'); $s.TargetPath = '{}'; $s.WorkingDirectory = '{}'; $s.Description = 'NOTCHelemetry by MarlGian'; $s.Save()",
        lnk.display().to_string().replace('\'', "''"),
        exe.display().to_string().replace('\'', "''"),
        work_dir.replace('\'', "''")
    );
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Respect Windows "Animation effects" / Reduce Motion setting (`SPI_GETCLIENTAREAANIMATION`).
/// Used to shorten/skip open/close and drag animations when client-area animations are disabled.
pub fn is_windows_animation_enabled() -> bool {
    let mut enabled = BOOL(1);
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok {
        enabled.as_bool()
    } else {
        true
    }
}

/// Returns `true` when Windows reports a fullscreen application, D3D fullscreen game,
/// or presentation mode in the foreground (via `SHQueryUserNotificationState`).
pub fn is_fullscreen_active() -> bool {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        ),
        Err(_) => false,
    }
}
