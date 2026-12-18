#[cfg(target_os = "windows")]
use crate::platform::windows_root_dir;
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Vec2};

pub(crate) const THEME_PRESETS: [(&str, [u8; 3], [u8; 3]); 5] = [
    ("Nocturne", [0x11, 0x14, 0x1C], [0x38, 0xBD, 0xF8]),
    ("Warm Ink", [0x16, 0x15, 0x13], [0xE5, 0xA0, 0x4D]),
    ("Forest", [0x11, 0x18, 0x15], [0x4C, 0xC3, 0x8A]),
    ("Paper", [0xF7, 0xF4, 0xEE], [0xC2, 0x5E, 0x28]),
    ("Ice", [0xF3, 0xF6, 0xFA], [0x02, 0x84, 0xC7]),
];

pub(crate) fn font_semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub(crate) fn font_mono_bold() -> FontFamily {
    FontFamily::Name("mono_bold".into())
}

#[cfg(target_os = "windows")]
fn load_first_font(names: &[&str]) -> Option<Vec<u8>> {
    let fonts_dir = windows_root_dir().join("Fonts");
    for name in names {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(name)) {
            return Some(bytes);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn load_first_font(paths: &[&str]) -> Option<Vec<u8>> {
    for rel in paths {
        let p = std::path::Path::new(rel);
        if p.is_absolute() {
            if let Ok(bytes) = std::fs::read(p) {
                return Some(bytes);
            }
        }
    }
    let home = std::env::var("HOME").ok();
    let mut roots = vec![
        std::path::PathBuf::from("/usr/share/fonts"),
        std::path::PathBuf::from("/usr/local/share/fonts"),
    ];
    if let Some(h) = home {
        roots.insert(0, std::path::PathBuf::from(&h).join(".local/share/fonts"));
        roots.insert(1, std::path::PathBuf::from(h).join(".fonts"));
    }
    for root in &roots {
        for rel in paths {
            let p = root.join(rel);
            if let Ok(bytes) = std::fs::read(p) {
                return Some(bytes);
            }
        }
    }
    None
}

pub(crate) fn configure_fonts(ctx: &egui::Context) {
    // Start from egui's built-in default_fonts so rendering falls back gracefully if system fonts are absent.
    // Proprietary OS fonts are NEVER bundled; they are loaded at runtime from standard OS font directories.
    let mut fonts = FontDefinitions::default();

    #[cfg(target_os = "windows")]
    let (sans_cands, semi_cands, mono_cands, mono_bold_cands) = (
        &["SegUIVar.ttf", "segoeui.ttf"][..],
        &["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf"][..],
        &["CascadiaMono.ttf", "consola.ttf"][..],
        &["consolab.ttf", "CascadiaMono.ttf", "seguisb.ttf"][..],
    );

    #[cfg(target_os = "linux")]
    let (sans_cands, semi_cands, mono_cands, mono_bold_cands) = (
        &[
            "inter/Inter-Regular.ttf",
            "cantarell/Cantarell-Regular.otf",
            "noto/NotoSans-Regular.ttf",
            "truetype/noto/NotoSans-Regular.ttf",
            "truetype/ubuntu/Ubuntu-R.ttf",
            "truetype/liberation/LiberationSans-Regular.ttf",
            "liberation/LiberationSans-Regular.ttf",
            "truetype/dejavu/DejaVuSans.ttf",
            "TTF/DejaVuSans.ttf",
        ][..],
        &[
            "inter/Inter-SemiBold.ttf",
            "cantarell/Cantarell-Bold.otf",
            "noto/NotoSans-SemiBold.ttf",
            "noto/NotoSans-Bold.ttf",
            "truetype/noto/NotoSans-Bold.ttf",
            "truetype/ubuntu/Ubuntu-M.ttf",
            "truetype/liberation/LiberationSans-Bold.ttf",
            "liberation/LiberationSans-Bold.ttf",
            "truetype/dejavu/DejaVuSans-Bold.ttf",
            "TTF/DejaVuSans-Bold.ttf",
        ][..],
        &[
            "TTF/JetBrainsMono-Regular.ttf",
            "truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "cascadia-code/CascadiaMono.ttf",
            "TTF/FiraCode-Regular.ttf",
            "noto/NotoSansMono-Regular.ttf",
            "truetype/liberation/LiberationMono-Regular.ttf",
            "truetype/dejavu/DejaVuSansMono.ttf",
            "TTF/DejaVuSansMono.ttf",
        ][..],
        &[
            "TTF/JetBrainsMono-Bold.ttf",
            "truetype/jetbrains-mono/JetBrainsMono-Bold.ttf",
            "TTF/FiraCode-Bold.ttf",
            "noto/NotoSansMono-Bold.ttf",
            "truetype/liberation/LiberationMono-Bold.ttf",
            "truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "TTF/DejaVuSansMono-Bold.ttf",
        ][..],
    );

    let mut has_sans = false;
    if let Some(bytes) = load_first_font(sans_cands) {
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
    if let Some(bytes) = load_first_font(semi_cands) {
        fonts.font_data.insert(
            "sans_semibold".to_owned(),
            FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(font_semibold())
            .or_default()
            .insert(0, "sans_semibold".to_owned());
    }

    if let Some(bytes) = load_first_font(mono_cands) {
        fonts
            .font_data
            .insert("sys_mono".to_owned(), FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "sys_mono".to_owned());
    }

    fonts
        .families
        .entry(font_mono_bold())
        .or_insert_with(|| default_mono.clone());
    if let Some(bytes) = load_first_font(mono_bold_cands) {
        fonts.font_data.insert(
            "sys_mono_bold".to_owned(),
            FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(font_mono_bold())
            .or_default()
            .insert(0, "sys_mono_bold".to_owned());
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

pub(crate) fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = Color32::TRANSPARENT;
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    ctx.set_style(style);
}
