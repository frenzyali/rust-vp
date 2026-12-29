//! The look of the app: fifteen colours, and the sizes, corners, spacing and type.
//!
//! Every colour and every text size the interface uses comes from this file; a test at the
//! bottom fails the build when another file under `ui/` names one itself.
use std::sync::{Arc, LazyLock};

use egui::epaint::Shadow;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Visuals};

/// The fifteen colours of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    /// The bar, the welcome screen.
    pub bg: Color32,
    /// Popovers, the playlist panel, windows, short messages.
    pub surface: Color32,
    /// Tiles, segmented tracks, fields, a pointed-at button on the bar.
    pub surface_2: Color32,
    /// A pointed-at row inside a popover, the chosen segment.
    pub surface_3: Color32,
    /// Hairlines and outlines.
    pub line: Color32,
    /// The empty part of a slider.
    pub rail: Color32,
    pub text: Color32,
    /// Secondary text, icons at rest.
    pub text_2: Color32,
    /// Captions, small labels, what is switched off.
    pub text_3: Color32,
    /// The played part, "on", the chosen entry, the main button.
    pub accent: Color32,
    pub accent_hover: Color32,
    /// Text and icons on top of the accent.
    pub on_accent: Color32,
    /// The handle of a slider or switch.
    pub knob: Color32,
    /// Errors.
    pub danger: Color32,
    /// The section that repeats.
    pub mark: Color32,
}

const fn hex(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Colors {
    const fn from_hex(hex: [u32; 15]) -> Self {
        let mut colors = [Color32::BLACK; 15];
        let mut index = 0;
        while index < hex.len() {
            colors[index] = self::hex(hex[index]);
            index += 1;
        }
        let [bg, surface, surface_2, surface_3, line, rail, text, text_2, text_3, accent, accent_hover, on_accent, knob, danger, mark] = colors;
        Self { bg, surface, surface_2, surface_3, line, rail, text, text_2, text_3, accent, accent_hover, on_accent, knob, danger, mark }
    }
}

/// Near-black with the blue of the app icon.
pub const MIDNIGHT: Colors = Colors::from_hex([
    0x0a0a0c, 0x16171a, 0x212327, 0x30333a, 0x2b2d33, 0x3b3e46, 0xf3f4f6, 0xa6aab3, 0x868a94, 0x4f8cff, 0x6ea1ff, 0x04122e, 0xffffff,
    0xff7a70, 0xffbf47,
]);
/// Behind the picture and inside the saved-picture frame: always black, like the edges of a
/// cinema screen.
pub const LETTERBOX: Color32 = Color32::BLACK;

// ------------------------------------------------------------------ the fixed scale

/// Corners: popovers and windows; buttons, tiles and fields; rows and the chosen segment.
pub const R_POP: u8 = 14;
pub const R_CTL: u8 = 10;
pub const R_SEG: u8 = 7;

/// Space: every gap and padding is one of these (or a sum of them).
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S6: f32 = 24.0;

/// The bar is this high at every window width; its top strip is the seek line's.
pub const BAR_H: f32 = 56.0;
pub const SEEK_ZONE: f32 = 14.0;
/// An icon button, and the icon inside it.
pub const IB: f32 = 36.0;
pub const ICON: f32 = 20.0;
/// A row in a popover.
pub const ROW: f32 = 40.0;
pub const POP_W: f32 = 320.0;
pub const PANEL_W: f32 = 320.0;

/// The five text sizes. There are no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    /// Small capital labels on tiles.
    Tiny,
    /// Captions, the time, values at the right of a row.
    Caption,
    /// Rows and buttons.
    Body,
    /// Titles of popovers and windows.
    Title,
    /// The line on the welcome screen.
    Hero,
}

static STRONG: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("strong".into()));

impl Text {
    #[cfg(test)]
    pub const ALL: [Self; 5] = [Self::Tiny, Self::Caption, Self::Body, Self::Title, Self::Hero];

    /// Height of the letters in points.
    pub const fn size(self) -> f32 {
        match self {
            Self::Tiny => 11.0,
            Self::Caption => 12.0,
            Self::Body => 14.0,
            Self::Title => 16.0,
            Self::Hero => 26.0,
        }
    }

    /// Distance from one line to the next, where text wraps.
    pub const fn line(self) -> f32 {
        match self {
            Self::Tiny => 14.0,
            Self::Caption => 16.0,
            Self::Body => 20.0,
            Self::Title => 22.0,
            Self::Hero => 32.0,
        }
    }

    /// The normal weight.
    pub fn regular(self) -> FontId {
        FontId::new(self.size(), FontFamily::Proportional)
    }

    /// The heavier weight: labels, titles, what is chosen.
    pub fn strong(self) -> FontId {
        FontId::new(self.size(), STRONG.clone())
    }
}

// ------------------------------------------------------------------ handing it to egui

/// Puts the typeface in place: Inter in two weights (SIL Open Font License, see
/// `assets/licenses/Inter-OFL.txt`), with egui's own fonts behind it for letters Inter lacks. Once, at the start.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let regular = include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf");
    let strong = include_bytes!("../../../../assets/fonts/inter/Inter-SemiBold.ttf");
    fonts.font_data.insert("Inter".to_owned(), Arc::new(FontData::from_static(regular)));
    fonts.font_data.insert("Inter-SemiBold".to_owned(), Arc::new(FontData::from_static(strong)));
    let behind = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: &[&str]| first.iter().map(|name| (*name).to_owned()).chain(behind.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, family(&["Inter"]));
    fonts.families.insert(STRONG.clone(), family(&["Inter-SemiBold", "Inter"]));
    fonts.families.entry(FontFamily::Monospace).or_default().push("Inter".to_owned());
    ctx.set_fonts(fonts);
}

fn colors_id() -> egui::Id {
    egui::Id::unique("rust-vp-colors")
}

/// The colours in use. Cheap: call it wherever something is painted.
pub fn colors(ctx: &egui::Context) -> Colors {
    ctx.data(|data| data.get_temp(colors_id())).unwrap_or(MIDNIGHT)
}

/// Switches to these colours. egui's own widgets (the text box, scroll bars, text selection) are
/// dressed to match; everything else paints itself from [`colors`].
pub fn apply(ctx: &egui::Context, colors: &Colors) {
    ctx.data_mut(|data| data.insert_temp(colors_id(), *colors));

    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(colors.text);
    visuals.panel_fill = colors.bg;
    visuals.window_fill = colors.surface;
    visuals.extreme_bg_color = colors.surface_2;
    visuals.faint_bg_color = colors.surface_2;
    visuals.window_stroke = Stroke::new(1.0, colors.line);
    visuals.window_corner_radius = CornerRadius::same(R_POP);
    // egui's own small popups: the tooltips.
    visuals.menu_corner_radius = CornerRadius::same(8);
    // The picture is a window of its own above the interface: nothing over it can cast a shadow.
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.selection.bg_fill = colors.surface_3;
    visuals.selection.stroke = Stroke::new(1.0, colors.text);
    visuals.hyperlink_color = colors.accent;
    visuals.text_cursor.stroke = Stroke::new(2.0, colors.accent);
    visuals.warn_fg_color = colors.mark;
    visuals.error_fg_color = colors.danger;

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = colors.surface;
    widgets.noninteractive.weak_bg_fill = colors.surface;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.line);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text);
    let states = [
        (&mut widgets.inactive, colors.surface_2, colors.text_2),
        (&mut widgets.hovered, colors.surface_3, colors.text),
        (&mut widgets.active, colors.surface_3, colors.text),
        (&mut widgets.open, colors.surface_3, colors.text),
    ];
    for (state, fill, text) in states {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.0, text);
        state.expansion = 0.0;
    }
    for state in [&mut widgets.noninteractive, &mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        state.corner_radius = CornerRadius::same(R_CTL);
    }

    // Both of egui's styles get the same look: Windows saying "light" or "dark" must not undo it.
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        // Nothing moves by itself: the window is painted by the processor, and only when something changed.
        style.animation_time = 0.0;
        style.spacing.item_spacing = egui::vec2(S2, S2);
        style.spacing.button_padding = egui::vec2(S3, S2);
        style.spacing.menu_margin = egui::Margin::symmetric(10, 5);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.interaction.selectable_labels = false;
        for font in style.text_styles.values_mut() {
            *font = Text::Body.regular();
        }
        style.text_styles.insert(egui::TextStyle::Small, Text::Caption.regular());
        style.text_styles.insert(egui::TextStyle::Heading, Text::Title.strong());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_scale_has_five_sizes() {
        let sizes: Vec<f32> = Text::ALL.iter().map(|text| text.size()).collect();
        assert_eq!(sizes, [11.0, 12.0, 14.0, 16.0, 26.0]);
        assert!(Text::ALL.iter().all(|text| text.line() > text.size()));
    }

    /// The rule that keeps the look in one place: only this file may name a colour or a text size.
    /// Every other file under `ui/` takes them from here.
    #[test]
    fn only_the_theme_names_colours_and_text_sizes() {
        const FORBIDDEN: [&str; 8] = [
            "Color32::from_",
            "Color32::WHITE",
            "Color32::BLACK",
            "Color32::GRAY",
            "Color32::RED",
            "FontId::",
            "FontFamily::",
            "hex_color!",
        ];
        // A text size written as a number: `.size(14.0)`. Sizes come from [`Text`].
        let sized = |code: &str| code.match_indices(".size(").any(|(at, word)| code[at + word.len()..].starts_with(|c: char| c.is_ascii_digit()));
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("ui");
        let mut checked = 0;
        for entry in std::fs::read_dir(&folder).expect("the ui folder") {
            let path = entry.expect("an entry").path();
            if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "theme.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a source file");
            for (number, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                for word in FORBIDDEN {
                    assert!(!code.contains(word), "{}:{}: `{word}` belongs in theme.rs: {}", path.display(), number + 1, line.trim());
                }
                assert!(!sized(code), "{}:{}: text sizes come from theme::Text: {}", path.display(), number + 1, line.trim());
            }
            checked += 1;
        }
        assert!(checked >= 10, "only {checked} files were looked at");
    }
}
