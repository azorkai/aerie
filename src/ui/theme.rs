//! Colors, spacing and the light / dark / system theme.

use egui::{Color32, FontFamily, FontId, TextStyle};

use crate::store::ThemeChoice;

/// Colors the widgets pick from, resolved per frame from the active visuals.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub like: Color32,
    pub repost: Color32,
    pub placeholder: Color32,
}

const DARK: Palette = Palette {
    bg: Color32::from_rgb(13, 17, 26),
    panel: Color32::from_rgb(17, 22, 33),
    card: Color32::from_rgb(22, 28, 41),
    card_hover: Color32::from_rgb(28, 35, 51),
    line: Color32::from_rgb(38, 47, 66),
    text: Color32::from_rgb(226, 231, 240),
    muted: Color32::from_rgb(132, 144, 166),
    accent: Color32::from_rgb(96, 165, 250),
    danger: Color32::from_rgb(248, 113, 113),
    like: Color32::from_rgb(244, 114, 182),
    repost: Color32::from_rgb(74, 222, 128),
    placeholder: Color32::from_rgb(34, 42, 60),
};

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(241, 244, 249),
    panel: Color32::from_rgb(250, 251, 253),
    card: Color32::from_rgb(255, 255, 255),
    card_hover: Color32::from_rgb(246, 248, 252),
    line: Color32::from_rgb(222, 228, 238),
    text: Color32::from_rgb(20, 27, 40),
    muted: Color32::from_rgb(98, 111, 133),
    accent: Color32::from_rgb(29, 99, 214),
    danger: Color32::from_rgb(200, 40, 40),
    like: Color32::from_rgb(213, 40, 120),
    repost: Color32::from_rgb(22, 140, 70),
    placeholder: Color32::from_rgb(226, 231, 240),
};

pub fn palette(dark: bool) -> Palette {
    if dark { DARK } else { LIGHT }
}

pub fn pal(ui: &egui::Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

fn visuals(dark: bool) -> egui::Visuals {
    let p = palette(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.card;
    v.faint_bg_color = p.card_hover;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.linear_multiply(if dark { 0.35 } else { 0.25 });
    v.selection.stroke.color = p.accent;
    v.window_stroke = egui::Stroke::new(1.0, p.line);
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.line);
    v.widgets.inactive.weak_bg_fill = p.card_hover;
    v.widgets.inactive.bg_fill = p.card_hover;
    v.widgets.hovered.bg_stroke.color = p.accent.linear_multiply(0.7);
    v
}

pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    ctx.set_theme(match choice {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
    });
    ctx.all_styles_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.5, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(20.0, FontFamily::Proportional),
        );
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.interaction.selectable_labels = false;
    });
}

/// Stable, readable color for an avatar placeholder, derived from the account name.
pub fn name_color(seed: &str) -> Color32 {
    const COLORS: [[u8; 3]; 8] = [
        [219, 114, 99],
        [111, 168, 121],
        [100, 150, 210],
        [200, 170, 80],
        [160, 120, 200],
        [80, 175, 175],
        [210, 120, 160],
        [140, 140, 150],
    ];
    let h = seed
        .bytes()
        .fold(5381u32, |h, c| h.wrapping_mul(33) ^ c as u32);
    let [r, g, b] = COLORS[h as usize % COLORS.len()];
    Color32::from_rgb(r, g, b)
}
