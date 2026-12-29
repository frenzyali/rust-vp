//! The strips between the title bar and the picture: something went wrong, files were dropped and
//! a question needs an answer, a new version is out. A strip takes room of its own, so it never
//! covers the picture.
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, CornerRadius, Layout, Rect, Stroke, Ui, pos2};

use super::icons::{self, Icon};
use super::theme::{ICON, S2, S3, S4, Text};
use super::widgets::{Button, IconButton, colors, region, tip};

/// What the icon at the left says about the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Problem,
    News,
    /// Something is going on, or a question is asked.
    Plain,
}

pub struct Strip<'a> {
    pub icon: Icon,
    pub tone: Tone,
    /// The start of the message, in the heavier weight; may be empty.
    pub strong: &'a str,
    pub text: &'a str,
    /// Buttons at the right: their words, and whether one is the main thing to do.
    pub buttons: &'a [(&'a str, bool)],
    /// A cross at the right end, with this as its tooltip.
    pub close: Option<&'a str>,
}

/// What was pressed on a strip.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StripClicks {
    /// The number of the button.
    pub button: Option<usize>,
    pub close: bool,
}

const MIN_HEIGHT: f32 = 44.0;

/// Shows the strip at the top of `rest`, and takes its room away from `rest`.
pub fn show(ui: &mut Ui, name: &str, rest: &mut Rect, strip: &Strip<'_>) -> StripClicks {
    let c = colors(ui);
    let mut clicks = StripClicks::default();
    let buttons: Vec<Button<'_>> =
        strip.buttons.iter().map(|(words, main)| if *main { Button::new(words).small().primary() } else { Button::new(words).small() }).collect();
    let buttons_width: f32 = buttons.iter().map(|button| button.size(ui).x + S2).sum();
    let close_width = if strip.close.is_some() { 36.0 } else { S2 };
    let text_left = rest.left() + S4 + ICON + S3;
    let text_width = (rest.right() - S2 - close_width - buttons_width - S2 - text_left).max(80.0);

    let mut job = LayoutJob::default();
    let line_height = Some(Text::Body.line());
    if !strip.strong.is_empty() {
        job.append(strip.strong, 0.0, TextFormat { font_id: Text::Body.strong(), color: c.text, line_height, ..Default::default() });
        job.append(" ", 0.0, TextFormat { font_id: Text::Body.regular(), color: c.text, line_height, ..Default::default() });
    }
    job.append(strip.text, 0.0, TextFormat { font_id: Text::Body.regular(), color: c.text, line_height, ..Default::default() });
    job.wrap.max_width = text_width;
    let words = ui.painter().layout_job(job);

    let height = (words.size().y + 2.0 * S3).max(MIN_HEIGHT).min(rest.height());
    let rect = Rect::from_min_max(rest.min, pos2(rest.right(), rest.top() + height));
    rest.min.y = rect.bottom();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.surface);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, c.line));
    let ink = match strip.tone {
        Tone::Problem => c.danger,
        Tone::News => c.accent,
        Tone::Plain => c.text_2,
    };
    // With more than one line of words, the icon keeps to the first line.
    let first_line = rect.top() + (height - words.size().y) / 2.0 + Text::Body.line() / 2.0;
    icons::paint(ui.painter(), strip.icon, pos2(rect.left() + S4 + ICON / 2.0, first_line), ICON, ink);
    ui.painter().with_clip_rect(rect).galley(pos2(text_left, rect.top() + (height - words.size().y) / 2.0), words, c.text);

    let mut right = region(ui, name, Rect::from_min_max(rect.min, pos2(rect.right() - S2, rect.bottom())), Layout::right_to_left(Align::Center));
    if let Some(close) = strip.close {
        clicks.close = tip(IconButton::new(Icon::Close).sized(36.0, 18.0).quiet().on_surface().show(&mut right), close, None).clicked();
    }
    // Laid out from the right, so the first button ends up leftmost.
    for (index, button) in buttons.into_iter().enumerate().rev() {
        right.add_space(if index + 1 == strip.buttons.len() && strip.close.is_some() { 0.0 } else { S2 });
        if button.show(&mut right).clicked() {
            clicks.button = Some(index);
        }
    }
    clicks
}
