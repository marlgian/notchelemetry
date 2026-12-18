use super::desktop::{home_dir, load_desktop_entry, split_exec_command, xdg_config_home};
use super::AppShortcut;
use crate::platform::is_x11_fullscreen_active;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(super) fn default_config_dir() -> PathBuf {
    xdg_config_home().join("notchelemetry")
}

/// Prompt the user to select a `.desktop` entry or executable via `zenity` or `kdialog`.
/// Returns `None` if neither dialog helper is installed or the user cancels.
pub fn pick_app_file() -> Option<AppShortcut> {
    let start_dir = "/usr/share/applications/";
    let chosen = run_zenity_picker(start_dir).or_else(|| run_kdialog_picker(start_dir))?;
    let trimmed = chosen.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if path.extension().and_then(|e| e.to_str()) == Some("desktop") {
        if let Some(entry) = load_desktop_entry(path) {
            return Some(AppShortcut {
                name: entry.name,
                path: trimmed.to_owned(),
            });
        }
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "App".to_owned());
    Some(AppShortcut {
        name,
        path: trimmed.to_owned(),
    })
}

fn run_zenity_picker(start_dir: &str) -> Option<String> {
    let out = Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Add Quick Shortcut — NOTCHelemetry",
            &format!("--filename={}", start_dir),
            "--file-filter=Desktop Applications (*.desktop) | *.desktop",
            "--file-filter=All Files | *",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn run_kdialog_picker(start_dir: &str) -> Option<String> {
    let out = Command::new("kdialog")
        .args([
            "--getopenfilename",
            start_dir,
            "Desktop Applications (*.desktop)|All Files (*)",
            "--title",
            "Add Quick Shortcut — NOTCHelemetry",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

pub fn launch_shortcut(path: &str) {
    let p = Path::new(path);
    if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
        if let Some(entry) = load_desktop_entry(p) {
            let args = split_exec_command(&entry.exec);
            if let Some((prog, rest)) = args.split_first() {
                if entry.terminal {
                    if let Some(term) = find_terminal_emulator() {
                        let _ = Command::new(term)
                            .arg("-e")
                            .arg(prog)
                            .args(rest)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                        return;
                    }
                }
                let _ = Command::new(prog)
                    .args(rest)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                return;
            }
        }
    }

    if p.is_file() {
        use std::os::unix::fs::PermissionsExt;
        let is_exec = fs::metadata(p)
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false);
        if is_exec {
            let _ = Command::new(p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            return;
        }
    }

    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn find_terminal_emulator() -> Option<&'static str> {
    if let Ok(term) = std::env::var("TERMINAL") {
        if !term.is_empty() {
            // Only return static known names or fall through to x-terminal-emulator
            if command_exists(&term) {
                return match term.as_str() {
                    "kitty" => Some("kitty"),
                    "alacritty" => Some("alacritty"),
                    "wezterm" => Some("wezterm"),
                    "foot" => Some("foot"),
                    "gnome-terminal" => Some("gnome-terminal"),
                    "konsole" => Some("konsole"),
                    _ => None,
                };
            }
        }
    }
    [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "kitty",
        "alacritty",
        "foot",
        "xterm",
    ]
    .into_iter()
    .find(|&cand| command_exists(cand))
}

fn command_exists(cmd: &str) -> bool {
    let Ok(path_var) = std::env::var("PATH") else {
        return false;
    };
    path_var
        .split(':')
        .any(|dir| Path::new(dir).join(cmd).is_file())
}

fn autostart_desktop_path() -> PathBuf {
    xdg_config_home()
        .join("autostart")
        .join("notchelemetry.desktop")
}

fn desktop_entry_contents(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=NOTCHelemetry\nComment=Desktop notch hardware monitor and quick app launcher\nExec=\"{}\"\nTerminal=false\nCategories=System;Monitor;\nX-GNOME-Autostart-enabled=true\n",
        exe.display()
    )
}

pub fn is_startup_enabled() -> bool {
    autostart_desktop_path().exists()
}

pub fn set_startup_enabled(enable: bool) -> bool {
    let path = autostart_desktop_path();
    if !enable {
        return !path.exists() || fs::remove_file(&path).is_ok();
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&path, desktop_entry_contents(&exe)).is_ok()
}

fn desktop_shortcut_path() -> PathBuf {
    let dir = std::env::var("XDG_DESKTOP_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join("Desktop"));
    dir.join("notchelemetry.desktop")
}

pub fn is_desktop_shortcut_present() -> bool {
    desktop_shortcut_path().exists()
}

pub fn set_desktop_shortcut(enable: bool) -> bool {
    let path = desktop_shortcut_path();
    if !enable {
        return !path.exists() || fs::remove_file(&path).is_ok();
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            return false;
        }
    }
    if fs::write(&path, desktop_entry_contents(&exe)).is_err() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
    true
}

/// Check GTK / KDE animation preferences without spawning a subprocess.
pub fn is_windows_animation_enabled() -> bool {
    if let Ok(val) = std::env::var("GTK_ENABLE_ANIMATIONS") {
        let v = val.trim();
        if v == "0" || v.eq_ignore_ascii_case("false") {
            return false;
        }
    }
    let gtk3 = xdg_config_home().join("gtk-3.0").join("settings.ini");
    if let Ok(text) = fs::read_to_string(gtk3) {
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == "gtk-enable-animations"
                    && (v.trim() == "0" || v.trim().eq_ignore_ascii_case("false"))
                {
                    return false;
                }
            }
        }
    }
    let kwinrc = xdg_config_home().join("kwinrc");
    if let Ok(text) = fs::read_to_string(kwinrc) {
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == "AnimationDurationFactor" {
                    if let Ok(f) = v.trim().parse::<f32>() {
                        if f <= 0.0 {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

/// Returns `true` when the active window on X11 has `_NET_WM_STATE_FULLSCREEN`.
/// Always returns `false` on pure Wayland where compositors do not expose global window state.
pub fn is_fullscreen_active() -> bool {
    is_x11_fullscreen_active()
}
