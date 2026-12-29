//! What stands in the picture's place when there is no picture: the welcome screen (nothing is
//! open), and two small cards that lie over the video window: one for a file that is sound only,
//! one while files are dragged over a film that plays.
use std::path::Path;

use egui::{Align, Align2, Context, CornerRadius, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::actions::Action;
use super::bar::format_time;
use super::icons::{self, Icon};
use super::playlist_panel::{count_words, display_name, file_icon};
use super::theme::{R_POP, S1, S2, S3, S4, S6, Text};
use super::widgets::{self, Button, Row, colors, one_line, put, region, text_button, tip};
use crate::settings::ResumeEntry;

/// What the welcome screen shows.
pub struct WelcomeInfo<'a> {
    /// Recently opened files, newest first.
    pub recent: &'a [String],
    /// Where files were left off.
    pub resume: &'a [ResumeEntry],
    /// The player works (without it nothing can be opened).
    pub can_play: bool,
    /// How many files are being dragged over the window (0 = none).
    pub dragging: usize,
}

/// The most files offered under "Carry on watching".
const MOST_RECENT: usize = 4;
const MARK: f32 = 56.0;
const RECENT_ROW: f32 = 46.0;

/// The square sign above the words: an icon on a round-cornered field.
fn mark(ui: &Ui, center: egui::Pos2, icon: Icon, icon_size: f32, fill: egui::Color32, ink: egui::Color32) {
    ui.painter().rect_filled(Rect::from_center_size(center, vec2(MARK, MARK)), CornerRadius::same(16), fill);
    icons::paint(ui.painter(), icon, center, icon_size, ink);
}

/// What to say while files hang over the window.
fn drop_words(count: usize) -> String {
    if count == 1 { "1 file".to_owned() } else { format!("{} \u{b7} they become a playlist", count_words(count)) }
}

/// The welcome screen, in `rect`.
pub fn show(ui: &mut Ui, rect: Rect, info: &WelcomeInfo<'_>) -> Vec<Action> {
    let mut actions = Vec::new();
    let c = colors(ui);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.bg);
    let dragging = info.dragging > 0;
    if dragging {
        ui.painter().rect_stroke(rect.shrink(S2), CornerRadius::same(R_POP), Stroke::new(2.0, c.accent), StrokeKind::Inside);
    }

    // The middle column: sign, two lines of words, the button, and the files to carry on with.
    let words_height = MARK + 20.0 + Text::Hero.line() + 6.0 + Text::Body.line();
    let button_height = if dragging { 0.0 } else { 22.0 + 44.0 };
    let recent_height = |rows: usize| if rows == 0 { 0.0 } else { 36.0 + Text::Tiny.line() + 6.0 + 10.0 + rows as f32 * RECENT_ROW };
    let room = rect.height() - 2.0 * S6;
    let mut rows = if dragging { 0 } else { info.recent.len().min(MOST_RECENT) };
    while rows > 0 && words_height + button_height + recent_height(rows) > room {
        rows -= 1;
    }
    let height = words_height + button_height + recent_height(rows);
    let x = rect.center().x;
    let mut y = (rect.center().y - height / 2.0).max(rect.top() + S2);
    let clip = ui.painter().with_clip_rect(rect);

    mark(ui, pos2(x, y + MARK / 2.0), Icon::Play, 30.0, c.accent, c.on_accent);
    y += MARK + 20.0;
    let (title, lede) = if dragging {
        ("Let go to play".to_owned(), drop_words(info.dragging))
    } else {
        ("Drop a video here".to_owned(), "or pick one from your PC. A whole folder works too.".to_owned())
    };
    let width = rect.width() - 2.0 * S4;
    put(&clip, pos2(x, y), Align2::CENTER_TOP, one_line(ui, &title, Text::Hero.strong(), c.text, width));
    y += Text::Hero.line() + 6.0;
    put(&clip, pos2(x, y), Align2::CENTER_TOP, one_line(ui, &lede, Text::Body.regular(), c.text_2, width));
    y += Text::Body.line();
    if dragging {
        return actions;
    }

    // The button, with its keys beside it.
    y += 22.0;
    let button = Button::new("Open files").icon(Icon::Open).primary().big().enabled(info.can_play);
    let button_width = button.size(ui).x;
    let keys = ["Ctrl", "O"];
    let keys_width = 30.0 + S1 + 22.0;
    let link_width = Button::new("Open link").big().size(ui).x;
    let whole = button_width + S3 + keys_width + S3 + link_width;
    let row = Rect::from_min_size(pos2(x - whole / 2.0, y), vec2(whole + 8.0, 44.0));
    let mut line = region(ui, "welcome_open", row, Layout::left_to_right(Align::Center));
    if button.show(&mut line).clicked() {
        actions.push(Action::OpenDialog);
    }
    line.add_space(S3);
    for key in keys {
        widgets::key(&mut line, key);
        line.add_space(S1);
    }
    line.add_space(S3);
    if tip(Button::new("Open link").big().enabled(info.can_play).show(&mut line), "A video, a stream or a TV channel list", Some("Ctrl+N")).clicked() {
        actions.push(Action::LinkBox);
    }
    y += 44.0;

    if rows > 0 {
        y += 36.0;
        let block = Rect::from_min_size(pos2(x - 220.0_f32.min(width / 2.0), y), vec2(440.0_f32.min(width), recent_height(rows) - 36.0));
        put(&clip, pos2(block.left() + S3, y + Text::Tiny.line() / 2.0), Align2::LEFT_CENTER, widgets::caps(ui, "Carry on watching", c.text_3));
        let link = Rect::from_min_max(pos2(block.left(), y - 6.0), pos2(block.right() - S1, y + Text::Tiny.line() + 6.0));
        let mut clear = region(ui, "welcome_clear", link, Layout::right_to_left(Align::Center));
        if tip(text_button(&mut clear, "Clear history", None, None), "Forget recent files and where each file was left off", None).clicked() {
            actions.push(Action::ClearHistory);
        }
        y += Text::Tiny.line() + 6.0;
        let card = Rect::from_min_max(pos2(block.left(), y), block.max);
        ui.painter().rect(card, CornerRadius::same(R_POP), c.surface, Stroke::new(1.0, c.line), StrokeKind::Inside);
        let mut list = region(ui, "welcome_recent", card.shrink(5.0), Layout::top_down(Align::Min));
        for name in info.recent.iter().take(rows) {
            let path = Path::new(name);
            let left_off = info.resume.iter().find(|entry| entry.path == *name).map(|entry| format!("stopped at {}", format_time(entry.seconds))).unwrap_or_default();
            let row = Row::new(&display_name(path)).lead(file_icon(path)).value(&left_off).height(RECENT_ROW).enabled(info.can_play).show(&mut list);
            if row.clicked() {
                actions.push(Action::OpenFiles(vec![path.to_path_buf()]));
            }
        }
    }
    actions
}

/// A card in the middle of the picture: a sign and two lines of words.
struct Card<'a> {
    /// The sign: its icon, how large that is, and whether it is in the accent colour.
    sign: (Icon, f32, bool),
    title: &'a str,
    lede: &'a str,
    outlined: bool,
}

const CARD_PADDING: f32 = 28.0;

impl Card<'_> {
    /// How large the card is over `picture`; `None` when that is too small for one (the mini player).
    fn size(picture: Rect) -> Option<Vec2> {
        let height = CARD_PADDING + MARK + 16.0 + Text::Hero.line() + 6.0 + Text::Body.line() + CARD_PADDING;
        (picture.width() >= 300.0 && picture.height() >= 220.0).then(|| vec2((picture.width() - 2.0 * S6).min(420.0), height))
    }

    fn paint(&self, ui: &Ui, rect: Rect) {
        let c = colors(ui);
        let line = if self.outlined { Stroke::new(2.0, c.accent) } else { Stroke::new(1.0, c.line) };
        ui.painter().rect(rect, CornerRadius::same(R_POP), c.surface, line, StrokeKind::Inside);
        let (icon, icon_size, strong) = self.sign;
        let (x, room) = (rect.center().x, rect.width() - 2.0 * CARD_PADDING);
        let mut y = rect.top() + CARD_PADDING;
        let (fill, ink) = if strong { (c.accent, c.on_accent) } else { (c.surface_2, c.text) };
        mark(ui, pos2(x, y + MARK / 2.0), icon, icon_size, fill, ink);
        y += MARK + 16.0;
        put(ui.painter(), pos2(x, y), Align2::CENTER_TOP, one_line(ui, self.title, Text::Hero.strong(), c.text, room));
        y += Text::Hero.line() + 6.0;
        put(ui.painter(), pos2(x, y), Align2::CENTER_TOP, one_line(ui, self.lede, Text::Body.regular(), c.text_2, room));
    }
}

/// For a file that has no picture: its name, so that the window is not just black. Drawn straight
/// into the window: the caller gives the video no room while this shows (see `App::ui`).
pub fn sound_card(ui: &Ui, picture: Rect, file: &Path) {
    let title = file.file_stem().map_or_else(|| display_name(file), |stem| stem.to_string_lossy().into_owned());
    // Under it the folder it is in: for music that is often the album.
    let folder = file.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(size) = Card::size(picture) {
        Card { sign: (Icon::Music, 28.0, false), title: &title, lede: &folder, outlined: false }.paint(ui, Rect::from_center_size(picture.center(), size));
    }
}

/// While files are dragged over a film that plays. It is an `Area`, smaller than the picture: the
/// video is a window above the interface that only makes room for those.
pub fn drop_card(ctx: &Context, picture: Rect, count: usize) {
    let Some(size) = Card::size(picture) else { return };
    let lede = count_words(count);
    let card = Card { sign: (Icon::Play, 30.0, true), title: "Let go to open", lede: &lede, outlined: true };
    let area = egui::Area::new(Id::unique("drop_card")).order(egui::Order::Middle).interactable(false).fade_in(false).pivot(Align2::CENTER_CENTER).fixed_pos(picture.center());
    area.show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        card.paint(ui, rect);
    });
}

#[cfg(test)]
mod tests {
    use super::drop_words;

    #[test]
    fn dropping_says_how_many_files() {
        assert_eq!(drop_words(1), "1 file");
        assert_eq!(drop_words(3), "3 files \u{b7} they become a playlist");
    }
}
