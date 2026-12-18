use super::AppShortcut;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopEntry {
    pub path: PathBuf,
    pub name: String,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
}

pub fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn xdg_config_home() -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
}

pub fn xdg_data_home() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
}

pub fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![xdg_data_home().join("applications")];
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    for part in data_dirs.split(':') {
        if !part.is_empty() {
            dirs.push(PathBuf::from(part).join("applications"));
        }
    }
    let home = home_dir();
    dirs.push(
        home.join(".local")
            .join("share")
            .join("flatpak")
            .join("exports")
            .join("share")
            .join("applications"),
    );
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
    dirs
}

/// Parse the `[Desktop Entry]` group of a freedesktop `.desktop` file.
pub fn parse_desktop_entry(path: &Path, content: &str) -> Option<DesktopEntry> {
    let mut in_main = false;
    let mut entry_type: Option<&str> = None;
    let mut name: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut terminal = false;
    let mut hidden = false;
    let mut no_display = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => entry_type = Some(val),
            "Name" if name.is_none() => name = Some(unescape_desktop_str(val)),
            "Exec" if exec.is_none() => exec = Some(val.to_owned()),
            "Icon" if icon.is_none() && !val.is_empty() => icon = Some(val.to_owned()),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if entry_type != Some("Application") || hidden || no_display {
        return None;
    }
    let name = name.filter(|s| !s.is_empty())?;
    let exec = exec.filter(|s| !s.is_empty())?;
    Some(DesktopEntry {
        path: path.to_path_buf(),
        name,
        exec,
        icon,
        terminal,
    })
}

fn unescape_desktop_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn load_desktop_entry(path: &Path) -> Option<DesktopEntry> {
    let content = fs::read_to_string(path).ok()?;
    parse_desktop_entry(path, &content)
}

/// Split an `Exec=` command line, removing freedesktop field codes (`%u`, `%U`, `%f`, `%F`, `%i`, etc.).
pub fn split_exec_command(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = exec.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => {
                quote = None;
            }
            Some('"') if c == '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            Some(_) => cur.push(c),
            None => match c {
                '"' | '\'' => quote = Some(c),
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                ch if ch.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    tokens
        .into_iter()
        .filter(|tok| {
            !(tok.starts_with('%')
                && tok.len() == 2
                && matches!(
                    tok.as_bytes()[1],
                    b'f' | b'F'
                        | b'u'
                        | b'U'
                        | b'd'
                        | b'D'
                        | b'n'
                        | b'N'
                        | b'i'
                        | b'c'
                        | b'k'
                        | b'v'
                        | b'm'
                ))
        })
        .map(|tok| tok.replace("%%", "%"))
        .collect()
}

/// Discover visible desktop applications in standard XDG directories (deduplicated by file name).
pub fn discover_applications() -> Vec<DesktopEntry> {
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();

    for dir in application_dirs() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Some(id) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if !seen_ids.insert(id) {
                continue;
            }
            if let Some(parsed) = load_desktop_entry(&path) {
                out.push(parsed);
            }
        }
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    out
}

/// Pick up to 6 neutral installed applications for `--demo` mode on Linux.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn demo_desktop_shortcuts() -> Vec<AppShortcut> {
    discover_applications()
        .into_iter()
        .filter(|e| !e.terminal)
        .take(6)
        .map(|e| AppShortcut {
            name: e.name,
            path: e.path.to_string_lossy().into_owned(),
        })
        .collect()
}

/// Resolve an XDG `Icon=` value to an existing raster `.png` icon path if available.
/// Returns `None` for missing icons or non-PNG icons (UI falls back to a letter badge).
pub fn resolve_icon_png(icon: &str) -> Option<PathBuf> {
    let trimmed = icon.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = Path::new(trimmed);
    if direct.is_absolute() && direct.exists() {
        if direct
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            .unwrap_or(false)
        {
            return Some(direct.to_path_buf());
        }
        return None;
    }

    let mut roots = vec![
        home_dir().join(".icons"),
        xdg_data_home().join("icons"),
        PathBuf::from("/usr/local/share/icons"),
        PathBuf::from("/usr/share/icons"),
    ];
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    for part in data_dirs.split(':') {
        if !part.is_empty() {
            let p = PathBuf::from(part).join("icons");
            if !roots.contains(&p) {
                roots.push(p);
            }
        }
    }

    let themes = ["hicolor", "Adwaita", "breeze", "Papirus", "Yaru"];
    let sizes = ["64x64", "48x48", "128x128", "32x32", "256x256", "96x96"];
    let categories = [
        "apps",
        "categories",
        "devices",
        "places",
        "actions",
        "status",
    ];

    let file_png = if trimmed.ends_with(".png") {
        trimmed.to_owned()
    } else {
        format!("{}.png", trimmed)
    };

    for root in &roots {
        if !root.exists() {
            continue;
        }
        for theme in &themes {
            let theme_dir = root.join(theme);
            if !theme_dir.exists() {
                continue;
            }
            for size in &sizes {
                for cat in &categories {
                    let cand = theme_dir.join(size).join(cat).join(&file_png);
                    if cand.exists() {
                        return Some(cand);
                    }
                }
            }
        }
    }

    let pixmap = PathBuf::from("/usr/share/pixmaps").join(&file_png);
    if pixmap.exists() {
        return Some(pixmap);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_desktop_entry_and_skips_hidden() {
        let valid = "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=gedit %U\nIcon=org.gnome.TextEditor\nTerminal=false\n";
        let entry = parse_desktop_entry(Path::new("/usr/share/applications/gedit.desktop"), valid)
            .expect("valid entry");
        assert_eq!(entry.name, "Text Editor");
        assert_eq!(entry.exec, "gedit %U");
        assert_eq!(entry.icon.as_deref(), Some("org.gnome.TextEditor"));
        assert!(!entry.terminal);

        let hidden = "[Desktop Entry]\nType=Application\nName=Hidden\nExec=foo\nNoDisplay=true\n";
        assert!(parse_desktop_entry(Path::new("hidden.desktop"), hidden).is_none());
    }

    #[test]
    fn splits_exec_and_strips_field_codes() {
        let parts = split_exec_command("/usr/bin/env \"FOO=bar baz\" myapp --flag %U %%literal");
        assert_eq!(
            parts,
            vec!["/usr/bin/env", "FOO=bar baz", "myapp", "--flag", "%literal"]
        );
    }
}
