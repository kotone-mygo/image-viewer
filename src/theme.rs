use std::collections::BTreeMap;
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, FontFamily, FontId, TextStyle};

pub(crate) const BG: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub(crate) const PANEL: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
pub(crate) const ACCENT: Color32 = Color32::from_rgb(0x4a, 0x9e, 0xff);
pub(crate) const TEXT: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
pub(crate) const MUTED: Color32 = Color32::from_rgb(0x8f, 0x8f, 0x93);
pub(crate) const CHECK_A: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1b);
pub(crate) const CHECK_B: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub(crate) const CARD_BG: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub(crate) const CARD_HOVER: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub(crate) const CHROME_BG: Color32 = Color32::from_rgb(0x10, 0x10, 0x12);
pub(crate) const ERROR_BG: Color32 = Color32::from_rgb(0x3a, 0x1c, 0x1c);
pub(crate) const TOAST_BG: Color32 = Color32::from_rgb(0x14, 0x22, 0x30);
pub(crate) const DANGER: Color32 = Color32::from_rgb(0xe0, 0x6c, 0x5c);
pub(crate) const WARN: Color32 = Color32::from_rgb(0xe0, 0xa0, 0x40);

pub(crate) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "noto_tc".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/NotoSansTC-subset.ttf"
        ))),
    );
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&fam) {
            list.push("noto_tc".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

pub(crate) fn apply_style(ctx: &egui::Context, px: f32) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.global_style_mut(|style| {
        style.text_styles = BTreeMap::from([
            (
                TextStyle::Heading,
                FontId::new(px * 1.3, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(px, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(px, FontFamily::Proportional)),
            (
                TextStyle::Small,
                FontId::new(px * 0.85, FontFamily::Proportional),
            ),
            (TextStyle::Monospace, FontId::monospace(px * 0.95)),
        ]);
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.visuals = visuals();
    });
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(0x26, 0x26, 0x26);
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = Color32::from_rgb(0x2a, 0x2a, 0x2a);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x2a, 0x2a, 0x2a);
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x36, 0x36, 0x36);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x36, 0x36, 0x36);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ACCENT);
    v.widgets.active.bg_fill = ACCENT.gamma_multiply(0.75);
    v.widgets.active.weak_bg_fill = ACCENT.gamma_multiply(0.75);
    v
}
