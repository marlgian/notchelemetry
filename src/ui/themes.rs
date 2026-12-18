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

pub(crate) fn configure_fonts(ctx: &egui::Context) {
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

pub(crate) fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = Color32::TRANSPARENT;
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    ctx.set_style(style);
}
