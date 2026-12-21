//! Operator UI colors: a light "pastel board" look (default) and a navy dark one.
//!
//! Only the operator window is themed. The audience picture, the live and next
//! previews and the stage display keep their own colors: they show the program,
//! not the app.
//!
//! Every color the operator UI paints comes from `p()` (the current palette) or
//! `kind_color`, so switching theme needs no other change.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Color32, CornerRadius, Shadow, Stroke, Visuals, vec2};

use crate::model::ItemKind;

/// The colors of one theme.
pub struct Palette {
    /// Behind the panels.
    pub bg: Color32,
    /// Cards, the top and bottom bars, buttons.
    pub surface: Color32,
    /// Hovered rows and buttons, faint stripes.
    pub surface_alt: Color32,
    /// Text fields.
    pub field: Color32,
    /// Slider rails, checkbox boxes: a step darker than the cards.
    pub control: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    /// Primary actions and selection.
    pub accent: Color32,
    pub accent_soft: Color32,
    /// On air.
    pub live: Color32,
    /// Up next.
    pub next: Color32,
    pub music: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub dark: bool,
}

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(238, 241, 250),
    surface: Color32::from_rgb(255, 255, 255),
    surface_alt: Color32::from_rgb(244, 246, 253),
    field: Color32::from_rgb(247, 248, 252),
    control: Color32::from_rgb(226, 231, 245),
    border: Color32::from_rgb(222, 227, 241),
    text: Color32::from_rgb(31, 36, 56),
    text_weak: Color32::from_rgb(108, 115, 140),
    accent: Color32::from_rgb(52, 104, 232),
    accent_soft: Color32::from_rgb(224, 233, 255),
    live: Color32::from_rgb(229, 72, 62),
    next: Color32::from_rgb(34, 150, 90),
    music: Color32::from_rgb(124, 72, 230),
    warn: Color32::from_rgb(206, 132, 16),
    danger: Color32::from_rgb(214, 58, 58),
    dark: false,
};

const DARK: Palette = Palette {
    bg: Color32::from_rgb(19, 23, 35),
    surface: Color32::from_rgb(29, 35, 52),
    surface_alt: Color32::from_rgb(38, 46, 66),
    field: Color32::from_rgb(23, 28, 42),
    control: Color32::from_rgb(48, 57, 80),
    border: Color32::from_rgb(52, 61, 86),
    text: Color32::from_rgb(232, 236, 247),
    text_weak: Color32::from_rgb(150, 158, 184),
    accent: Color32::from_rgb(98, 142, 255),
    accent_soft: Color32::from_rgb(42, 58, 100),
    live: Color32::from_rgb(242, 92, 80),
    next: Color32::from_rgb(72, 204, 128),
    music: Color32::from_rgb(170, 140, 255),
    warn: Color32::from_rgb(242, 182, 50),
    danger: Color32::from_rgb(242, 104, 104),
    dark: true,
};

static IS_DARK: AtomicBool = AtomicBool::new(false);

/// The current palette.
pub fn p() -> &'static Palette {
    if IS_DARK.load(Ordering::Relaxed) {
        &DARK
    } else {
        &LIGHT
    }
}

/// Card corners, as on the board the look comes from.
pub const RADIUS: u8 = 14;
const WIDGET_RADIUS: u8 = 9;

/// Switches the operator UI to the light or dark theme.
pub fn apply(ctx: &egui::Context, dark: bool) {
    IS_DARK.store(dark, Ordering::Relaxed);
    let c = p();
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = c.bg;
    v.window_fill = c.surface;
    v.extreme_bg_color = c.field;
    v.faint_bg_color = c.surface_alt;
    v.window_stroke = Stroke::new(1.0, c.border);
    v.window_corner_radius = CornerRadius::same(RADIUS);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 110 } else { 34 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 90 } else { 26 }),
    };
    v.hyperlink_color = c.accent;
    v.warn_fg_color = c.warn;
    v.error_fg_color = c.danger;
    v.selection.bg_fill = c.accent_soft;
    v.selection.stroke = Stroke::new(1.0, c.accent);
    v.override_text_color = Some(c.text);
    let radius = CornerRadius::same(WIDGET_RADIUS);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c.surface;
    w.noninteractive.weak_bg_fill = c.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
    w.noninteractive.corner_radius = radius;
    w.inactive.bg_fill = c.control;
    w.inactive.weak_bg_fill = c.surface;
    w.inactive.bg_stroke = Stroke::new(1.0, c.border);
    w.inactive.fg_stroke = Stroke::new(1.0, c.text);
    w.inactive.corner_radius = radius;
    w.hovered.bg_fill = c.accent_soft;
    w.hovered.weak_bg_fill = c.accent_soft;
    w.hovered.bg_stroke = Stroke::new(1.0, c.accent);
    w.hovered.fg_stroke = Stroke::new(1.5, c.text);
    w.hovered.corner_radius = radius;
    w.active.bg_fill = c.accent_soft;
    w.active.weak_bg_fill = c.accent_soft;
    w.active.bg_stroke = Stroke::new(1.5, c.accent);
    // egui's "strong" text takes the active text color
    w.active.fg_stroke = Stroke::new(2.0, c.text);
    w.active.corner_radius = radius;
    w.open.bg_fill = c.accent_soft;
    w.open.weak_bg_fill = c.accent_soft;
    w.open.bg_stroke = Stroke::new(1.0, c.accent);
    w.open.fg_stroke = Stroke::new(1.0, c.text);
    w.open.corner_radius = radius;
    ctx.set_visuals_of(
        if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        },
        v,
    );
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(11.0, 6.0);
        s.spacing.interact_size.y = 26.0;
    });
}

/// The saturated color of an item kind: its row stripe, icon disc and header.
pub fn kind_color(kind: &ItemKind) -> Color32 {
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    match kind {
        ItemKind::Section { color } => rgb(*color),
        ItemKind::Text { .. } => Color32::from_rgb(124, 58, 237),
        ItemKind::Pdf { .. } => Color32::from_rgb(53, 102, 224),
        ItemKind::Image { .. } | ItemKind::ImageFolder { .. } => Color32::from_rgb(62, 158, 84),
        ItemKind::Video { .. } => Color32::from_rgb(36, 148, 128),
        ItemKind::Audio { .. } => Color32::from_rgb(222, 128, 40),
        ItemKind::Countdown { .. } => Color32::from_rgb(219, 68, 130),
        ItemKind::Clock { .. } => Color32::from_rgb(84, 92, 214),
        ItemKind::Whiteboard { .. } => Color32::from_rgb(204, 150, 24),
        ItemKind::Blank { .. } => Color32::from_rgb(98, 108, 132),
        ItemKind::Windows { .. } => Color32::from_rgb(14, 146, 196),
    }
}

/// `color` washed toward the card color: the pastel fill of a selected row.
pub fn tint(color: Color32, amount: f32) -> Color32 {
    let base = p().surface;
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color32::from_rgb(
        mix(base.r(), color.r()),
        mix(base.g(), color.g()),
        mix(base.b(), color.b()),
    )
}

/// White or near-black, whichever reads better on `fill`.
pub fn on(fill: Color32) -> Color32 {
    let l = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32;
    if l > 170.0 {
        Color32::from_rgb(24, 28, 44)
    } else {
        Color32::WHITE
    }
}

/// A white (or navy) card with rounded corners and a soft shadow.
pub fn card() -> egui::Frame {
    let c = p();
    egui::Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(egui::Margin::same(12))
        .shadow(Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_black_alpha(if c.dark { 60 } else { 14 }),
        })
}

/// The board background around the cards (side and central panels).
pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(p().bg)
        .inner_margin(egui::Margin::same(10))
}

/// The top and bottom bars: the card color edge to edge.
pub fn bar_frame() -> egui::Frame {
    let c = p();
    egui::Frame::new()
        .fill(c.surface)
        .stroke(Stroke::new(1.0, c.border))
        .inner_margin(egui::Margin::symmetric(14, 9))
}

/// A small rounded label, like the counts beside the board's column names.
pub fn chip(ui: &mut egui::Ui, text: &str) {
    let c = p();
    egui::Frame::new()
        .fill(c.accent_soft)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(12.0).color(c.accent));
        });
}

/// A colored pill with white text: "ĐANG CHIẾU", "KẾ TIẾP".
pub fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(12.0)
                    .strong()
                    .color(on(color)),
            );
        });
}

/// A filled button for the main action of a place (white text on `fill`).
pub fn filled(text: impl Into<String>, fill: Color32) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text.into()).strong().color(on(fill)))
        .fill(fill)
        .stroke(Stroke::NONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_fills_stays_readable() {
        assert_eq!(on(Color32::WHITE), Color32::from_rgb(24, 28, 44));
        assert_eq!(on(LIGHT.accent), Color32::WHITE);
        assert_eq!(
            on(Color32::from_rgb(255, 214, 10)),
            Color32::from_rgb(24, 28, 44)
        );
    }

    #[test]
    fn tint_runs_from_the_card_to_the_color() {
        IS_DARK.store(false, Ordering::Relaxed);
        let c = Color32::from_rgb(124, 58, 237);
        assert_eq!(tint(c, 0.0), LIGHT.surface);
        assert_eq!(tint(c, 1.0), c);
    }
}
