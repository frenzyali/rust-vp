//! The look of the app: a dark theme with the blue of the icon as its accent.
use egui::{Color32, CornerRadius, Stroke, Visuals};

/// The accent colour (the blue of the app icon).
pub const ACCENT: Color32 = Color32::from_rgb(40, 104, 240);
const ACCENT_SOFT: Color32 = Color32::from_rgb(33, 70, 150);

pub fn apply(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    let round = CornerRadius::same(6);

    // Surfaces: near-black picture area, slightly lighter panels and menus.
    visuals.panel_fill = Color32::from_rgb(24, 26, 31);
    visuals.window_fill = Color32::from_rgb(30, 33, 40);
    visuals.extreme_bg_color = Color32::from_rgb(14, 15, 18);
    visuals.faint_bg_color = Color32::from_rgb(30, 33, 40);
    visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(54, 59, 70));
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    // Controls: rounded, clearly different when hovered and pressed, accent when active.
    let w = &mut visuals.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(46, 50, 60));
    w.inactive.bg_fill = Color32::from_rgb(44, 48, 58);
    w.inactive.weak_bg_fill = Color32::from_rgb(44, 48, 58);
    w.hovered.bg_fill = Color32::from_rgb(58, 64, 78);
    w.hovered.weak_bg_fill = Color32::from_rgb(58, 64, 78);
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.bg_fill = ACCENT;
    w.active.weak_bg_fill = ACCENT;
    w.open.bg_fill = Color32::from_rgb(52, 58, 72);
    w.open.weak_bg_fill = Color32::from_rgb(52, 58, 72);
    for style in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        style.corner_radius = round;
    }

    // The chosen entry in a menu / list, text selection.
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(150, 190, 255));
    visuals.hyperlink_color = Color32::from_rgb(120, 170, 255);

    // The seek and volume bars fill up to the handle.
    visuals.slider_trailing_fill = true;

    ctx.set_visuals(visuals);
    ctx.global_style_mut(|style| {
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.item_spacing = egui::vec2(6.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(8);
    });
}
