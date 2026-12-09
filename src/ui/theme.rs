//! Colours, fonts and the overall egui style. The palette matches the Python version.

use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId};

pub const BG: Color32 = Color32::from_rgb(0x0d, 0x0f, 0x14);
pub const SURFACE: Color32 = Color32::from_rgb(0x15, 0x18, 0x21);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x1b, 0x25);
pub const TILE: Color32 = Color32::from_rgb(0x1c, 0x21, 0x30);
pub const TILE_HOVER: Color32 = Color32::from_rgb(0x25, 0x2b, 0x3c);
pub const BORDER: Color32 = Color32::from_rgb(0x2b, 0x32, 0x44);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xee, 0xf5);
pub const MUTED: Color32 = Color32::from_rgb(0x90, 0x97, 0xab);
pub const DIM: Color32 = Color32::from_rgb(0x5e, 0x66, 0x7b);
pub const ACCENT: Color32 = Color32::from_rgb(0x8b, 0x5c, 0xf6);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x9d, 0x76, 0xf9);
pub const GOOD: Color32 = Color32::from_rgb(0x22, 0xc5, 0x5e);
pub const WARN: Color32 = Color32::from_rgb(0xf5, 0x9e, 0x0b);
pub const BAD: Color32 = Color32::from_rgb(0xf4, 0x3f, 0x5e);
pub const WHITE: Color32 = Color32::WHITE;
pub const PINK: Color32 = Color32::from_rgb(0xec, 0x48, 0x99);

pub const TILE_COLORS: [Color32; 10] = [
    Color32::from_rgb(0x8b, 0x5c, 0xf6),
    Color32::from_rgb(0xec, 0x48, 0x99),
    Color32::from_rgb(0xf9, 0x73, 0x16),
    Color32::from_rgb(0xea, 0xb3, 0x08),
    Color32::from_rgb(0x22, 0xc5, 0x5e),
    Color32::from_rgb(0x06, 0xb6, 0xd4),
    Color32::from_rgb(0x3b, 0x82, 0xf6),
    Color32::from_rgb(0xf4, 0x3f, 0x5e),
    Color32::from_rgb(0x14, 0xb8, 0xa6),
    Color32::from_rgb(0xa8, 0x55, 0xf7),
];

pub fn tile_color(name: &str) -> Color32 {
    TILE_COLORS[crate::library::tile_color_index(name, TILE_COLORS.len())]
}

/// Mixes `a` toward `b` by `t` (0 = a, 1 = b).
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn title() -> FontId {
    FontId::new(22.5, bold())
}
pub fn subtitle() -> FontId {
    FontId::proportional(12.0)
}
pub fn h2() -> FontId {
    FontId::new(17.0, bold())
}
pub fn big() -> FontId {
    FontId::new(27.0, bold())
}
pub fn body() -> FontId {
    FontId::proportional(13.5)
}
pub fn body_bold() -> FontId {
    FontId::new(13.5, bold())
}
pub fn tile() -> FontId {
    FontId::new(14.5, bold())
}
pub fn small() -> FontId {
    FontId::proportional(12.0)
}
pub fn small_bold() -> FontId {
    FontId::new(12.0, bold())
}
pub fn icon() -> FontId {
    FontId::proportional(17.0)
}
pub fn icon_small() -> FontId {
    FontId::proportional(14.0)
}
pub fn icon_big() -> FontId {
    FontId::proportional(34.0)
}

fn load(fonts: &mut FontDefinitions, name: &str, candidates: &[&str]) -> bool {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            return true;
        }
    }
    false
}

/// Segoe UI on Windows (it covers Arabic and most scripts), Phosphor icons, then egui's own
/// fonts as a fallback.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();

    let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let path = |f: &str| format!(r"{windows}\Fonts\{f}");
    let (regular, bold_file, symbols) = (path("segoeui.ttf"), path("segoeuib.ttf"), path("seguisym.ttf"));
    let have_regular = load(&mut fonts, "ui", &[&regular, "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]);
    let have_bold = load(&mut fonts, "ui-bold", &[&bold_file, "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]);
    let have_symbols = load(&mut fonts, "symbols", &[&symbols]);

    let mut proportional = Vec::new();
    if have_regular {
        proportional.push("ui".to_owned());
    }
    proportional.extend(defaults.iter().cloned());
    if have_symbols {
        proportional.push("symbols".to_owned());
    }
    let mut bold_family = Vec::new();
    if have_bold {
        bold_family.push("ui-bold".to_owned());
    }
    bold_family.extend(proportional.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(bold(), bold_family);
    fonts.font_data.insert("phosphor".into(), Arc::new(FontData::from_static(super::icons::FONT)));
    for family in [FontFamily::Proportional, bold()] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.insert(list.len().min(1), "phosphor".into());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn install_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG;
        v.window_fill = SURFACE;
        v.extreme_bg_color = TILE;
        v.faint_bg_color = CARD;
        v.override_text_color = None;
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
        v.selection.stroke = egui::Stroke::new(1.0, WHITE);
        v.text_cursor.stroke = egui::Stroke::new(2.0, TEXT);
        v.window_stroke = egui::Stroke::new(1.0, BORDER);
        v.window_corner_radius = egui::CornerRadius::same(14);
        v.menu_corner_radius = egui::CornerRadius::same(10);
        v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
        let widgets = [
            (&mut v.widgets.noninteractive, CARD, TEXT),
            (&mut v.widgets.inactive, TILE, TEXT),
            (&mut v.widgets.hovered, TILE_HOVER, TEXT),
            (&mut v.widgets.active, TILE_HOVER, WHITE),
            (&mut v.widgets.open, TILE_HOVER, TEXT),
        ];
        for (w, fill, fg) in widgets {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.fg_stroke = egui::Stroke::new(1.0, fg);
            w.corner_radius = egui::CornerRadius::same(10);
            w.bg_stroke = egui::Stroke::new(1.0, BORDER);
        }
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, DIM);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, ACCENT);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.combo_height = 320.0;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.text_styles.insert(egui::TextStyle::Body, body());
        style.text_styles.insert(egui::TextStyle::Button, body());
        style.text_styles.insert(egui::TextStyle::Small, small());
        style.text_styles.insert(egui::TextStyle::Heading, h2());
        style.interaction.selectable_labels = false;
    });
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}
