//! Visual language for the app: near-black surfaces, one lime accent, MiSans
//! for text and JetBrains Mono for numbers.

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Visuals,
};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x0a, 0x0b, 0x0d);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x0d, 0x0f, 0x12);
pub const CARD: Color32 = Color32::from_rgb(0x14, 0x17, 0x1c);
pub const CARD_HI: Color32 = Color32::from_rgb(0x1b, 0x20, 0x27);
pub const BORDER: Color32 = Color32::from_rgb(0x25, 0x2a, 0x33);
pub const TEXT: Color32 = Color32::from_rgb(0xe9, 0xeb, 0xef);
pub const MUTED: Color32 = Color32::from_rgb(0x8a, 0x92, 0x9f);
pub const FAINT: Color32 = Color32::from_rgb(0x5b, 0x62, 0x6e);
pub const ACCENT: Color32 = Color32::from_rgb(0xbe, 0xf2, 0x4c);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x24, 0x31, 0x16);
pub const WARN: Color32 = Color32::from_rgb(0xff, 0xb8, 0x4d);
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x60, 0x57);

const PROPORTIONAL_CANDIDATES: &[&str] = &[
    "/home/goku/.local/share/fonts/MiSans/MiSans-Regular.ttf",
    "/home/goku/.local/share/fonts/MiSans/MiSans-Medium.ttf",
    "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
];

const MONO_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf",
    "/usr/share/fonts/truetype/jetbrains/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
];

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.all_styles_mut(style);
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    if let Some(bytes) = PROPORTIONAL_CANDIDATES
        .iter()
        .find_map(|p| std::fs::read(p).ok())
    {
        fonts
            .font_data
            .insert("atk-body".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "atk-body".to_owned());
    }
    if let Some(bytes) = MONO_CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts
            .font_data
            .insert("atk-mono".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "atk-mono".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn style(style: &mut egui::Style) {
    use FontFamily::{Monospace, Proportional};
    style.override_text_style = None;
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::new(24.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::new(14.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::new(11.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::new(13.0, Monospace));

    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.slider_width = 170.0;
    style.spacing.combo_width = 150.0;
    style.spacing.window_margin = egui::Margin::same(16);

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = CARD_HI;
    visuals.faint_bg_color = CARD;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.text_cursor.stroke = Stroke::new(1.5, ACCENT);
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.weak_bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = CARD_HI;
    visuals.widgets.inactive.weak_bg_fill = CARD_HI;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x24, 0x2a, 0x33);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x24, 0x2a, 0x33);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x3a, 0x42, 0x4e));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open = visuals.widgets.hovered;
    style.visuals = visuals;
}
