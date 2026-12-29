//! The panel at the right of the picture, with three lists: "Up next" (the playlist: click to play,
//! move, remove, add, shuffle, repeat) and "Recent" (the files opened lately, and where each was
//! left off) and "Links" (see `links.rs`).
use std::path::Path;

use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::actions::Action;
use super::bar::format_time;
use super::icons::{self, Icon};
use super::links::{self, Channels};
use super::theme::{IB, R_SEG, S1, S2, S3, S4, Text};
use super::widgets::{self, IconButton, Row, colors, one_line, put, region, segmented, text_button, tip};
use crate::playlist::{Playlist, Repeat};
use crate::settings::ResumeEntry;

/// Which of the lists shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Next,
    Recent,
    Links,
}

/// What the panel shows.
pub struct PanelInfo<'a> {
    pub playlist: &'a Playlist,
    /// The last file asked for, when it could not be opened.
    pub failed: Option<&'a str>,
    pub tab: Tab,
    /// Recently opened files, newest first.
    pub recent: &'a [String],
    /// Where files were left off.
    pub resume: &'a [ResumeEntry],
    pub next_in_folder: bool,
    /// The player works (without it nothing can be opened).
    pub can_play: bool,
}

const ITEM: f32 = 44.0;

pub fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

/// A file with sound only, going by its name: it gets the note icon.
pub fn is_sound(path: &Path) -> bool {
    const SOUND: [&str; 13] = ["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif", "ape", "mka", "wv"];
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| SOUND.iter().any(|sound| e.eq_ignore_ascii_case(sound)))
}

pub fn file_icon(path: &Path) -> Icon {
    if is_sound(path) { Icon::Music } else { Icon::File }
}

/// `1 file`, `6 files`.
pub fn count_words(count: usize) -> String {
    if count == 1 { "1 file".to_owned() } else { format!("{count} files") }
}

/// What stands in front of a file in the playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lead {
    Number,
    /// The bars that say "playing now".
    Playing,
    /// This is where the playlist is, but the file could not be opened.
    Failed,
}

fn lead_for(path: &Path, current: bool, failed: Option<&str>) -> Lead {
    match (current, failed) {
        (false, _) => Lead::Number,
        (true, Some(name)) if path.to_string_lossy() == name => Lead::Failed,
        (true, _) => Lead::Playing,
    }
}

/// Grey words in the middle of an empty list.
fn nothing(ui: &Ui, rect: Rect, text: &str) {
    let words = widgets::paragraph(ui, text, Text::Body, colors(ui).text_3, rect.width() - 2.0 * S4);
    put(ui.painter(), pos2(rect.left() + S4, rect.top() + S4), Align2::LEFT_TOP, words);
}

/// One line of a list. `lead` is drawn in the narrow column at the left; `trail` is how much room
/// the caller needs at the right for what it puts there. Returns the row, and where the name ends.
fn item(ui: &mut Ui, name: &str, now: bool, trail: impl Fn(bool) -> f32, lead: impl FnOnce(&Ui, egui::Pos2, bool)) -> (egui::Response, bool) {
    let c = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ITEM), Sense::click());
    // Also while the pointer is on one of the small buttons at the right of the row.
    let pointed = response.contains_pointer();
    if ui.is_rect_visible(rect) {
        if pointed || now {
            ui.painter().rect_filled(rect, CornerRadius::same(R_SEG), if pointed { c.surface_3 } else { c.surface_2 });
        }
        lead(ui, pos2(rect.left() + S1 + 14.0, rect.center().y), pointed);
        let left = rect.left() + S1 + 28.0 + S2;
        let font = if now { Text::Body.strong() } else { Text::Body.regular() };
        let words = one_line(ui, name, font, c.text, rect.right() - trail(pointed) - left);
        put(ui.painter(), pos2(left, rect.center().y), Align2::LEFT_CENTER, words);
        if response.has_focus() {
            ui.painter().rect_stroke(rect, CornerRadius::same(R_SEG), Stroke::new(2.0, c.text), egui::StrokeKind::Inside);
        }
    }
    (response, pointed)
}

fn up_next(ui: &mut Ui, tools: Rect, list: Rect, foot: Rect, info: &PanelInfo<'_>, actions: &mut Vec<Action>) {
    const SMALL: f32 = 28.0;
    let c = colors(ui);
    let playlist = info.playlist;
    let count = playlist.items().len();

    let mut row = region(ui, "panel_tools", tools, Layout::right_to_left(Align::Center));
    row.spacing_mut().item_spacing.x = 2.0;
    let small = |icon: Icon| IconButton::new(icon).sized(32.0, 18.0).quiet().on_surface();
    if tip(small(Icon::Plus).enabled(info.can_play).show(&mut row), "Add files", Some("Ctrl+A")).clicked() {
        actions.push(Action::AddDialog);
    }
    let repeat = playlist.repeat();
    let icon = if repeat == Repeat::One { Icon::RepeatOne } else { Icon::Repeat };
    if tip(small(icon).on(repeat != Repeat::Off).show(&mut row), repeat.label(), Some("R")).clicked() {
        actions.push(Action::CycleRepeat);
    }
    if tip(small(Icon::Shuffle).on(playlist.shuffle()).show(&mut row), if playlist.shuffle() { "Shuffle: on" } else { "Shuffle: off" }, Some("S")).clicked() {
        actions.push(Action::ToggleShuffle);
    }
    if count > 0 && text_button(&mut row, "Clear", None, None).clicked() {
        actions.push(Action::ClearPlaylist);
    }
    let words = if count == 0 { "No files".to_owned() } else { count_words(count) };
    put(ui.painter(), pos2(tools.left() + S4 - S2, tools.center().y), Align2::LEFT_CENTER, one_line(ui, &words, Text::Caption.regular(), c.text_3, 120.0));

    if count == 0 {
        nothing(ui, list, "Nothing to play yet. Drop files on the window, or add some with the plus above.");
    } else {
        let mut body = region(ui, "panel_list", list, Layout::top_down(Align::Min));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut body, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let last = count - 1;
            for (index, path) in playlist.items().iter().enumerate() {
                let now = playlist.current_index() == Some(index);
                let number = (index + 1).to_string();
                let lead = |ui: &Ui, at: egui::Pos2, _pointed: bool| match lead_for(path, now, info.failed) {
                    Lead::Playing => icons::paint(ui.painter(), Icon::Bars, at, 16.0, colors(ui).accent),
                    Lead::Failed => icons::paint(ui.painter(), Icon::Warning, at, 16.0, colors(ui).danger),
                    Lead::Number => {
                        put(ui.painter(), at, Align2::CENTER_CENTER, one_line(ui, &number, Text::Caption.regular(), colors(ui).text_3, 28.0));
                    }
                };
                // Room for the three small buttons while the pointer is on the row.
                let trail = |pointed: bool| if pointed { 6.0 + 3.0 * SMALL + S2 } else { S3 };
                let (response, pointed) = item(ui, &display_name(path), now, trail, lead);
                let rect = response.rect;
                if pointed {
                    let button = |slot: f32| Rect::from_min_size(pos2(rect.right() - 6.0 - slot * SMALL, rect.center().y - SMALL / 2.0), vec2(SMALL, SMALL));
                    let tiny = |icon: Icon| IconButton::new(icon).sized(SMALL, 16.0).quiet().on_surface();
                    if tip(tiny(Icon::Close).put(ui, button(1.0), response.id.with("remove")), "Remove from the list", None).clicked() {
                        actions.push(Action::RemoveAt { index, path: path.clone() });
                    }
                    if tip(tiny(Icon::Down).enabled(index < last).put(ui, button(2.0), response.id.with("down")), "Move down", None).clicked() {
                        actions.push(Action::MoveItem { from: index, to: index + 1, path: path.clone() });
                    }
                    if tip(tiny(Icon::Up).enabled(index > 0).put(ui, button(3.0), response.id.with("up")), "Move up", None).clicked() {
                        actions.push(Action::MoveItem { from: index, to: index.saturating_sub(1), path: path.clone() });
                    }
                }
                // A press on a small button that is greyed out must not play the row instead.
                let buttons = Rect::from_min_max(pos2(rect.right() - 6.0 - 3.0 * SMALL, rect.top()), rect.max);
                let on_buttons = response.interact_pointer_pos().is_some_and(|at| buttons.contains(at));
                // The name is often cut short: the whole of it, and where the file is.
                if response.on_hover_text(path.to_string_lossy()).clicked() && !on_buttons {
                    actions.push(Action::PlayIndex { index, path: path.clone() });
                }
            }
        });
    }

    ui.painter().hline(foot.x_range(), foot.top() + 0.5, Stroke::new(1.0, c.line));
    let mut bottom = region(ui, "panel_foot", foot.shrink2(vec2(S2, 6.0)), Layout::top_down(Align::Min));
    let next = Row::new("Play the next episode in the folder").plain().toggle(info.next_in_folder).show(&mut bottom);
    if tip(next, "When a file opened on its own ends, play the next episode in its folder", None).clicked() {
        actions.push(Action::ToggleNextInFolder);
    }
}

fn recent(ui: &mut Ui, tools: Rect, list: Rect, info: &PanelInfo<'_>, actions: &mut Vec<Action>) {
    let c = colors(ui);
    let mut row = region(ui, "panel_tools", tools, Layout::right_to_left(Align::Center));
    if !info.recent.is_empty() && tip(text_button(&mut row, "Clear history", None, None), "Forget recent files and where each file was left off", None).clicked() {
        actions.push(Action::ClearHistory);
    }
    let words = if info.recent.is_empty() { "No files yet".to_owned() } else { format!("Last {}", count_words(info.recent.len())) };
    put(ui.painter(), pos2(tools.left() + S4 - S2, tools.center().y), Align2::LEFT_CENTER, one_line(ui, &words, Text::Caption.regular(), c.text_3, 140.0));

    if info.recent.is_empty() {
        nothing(ui, list, "Files you open are listed here, so that you can carry on where you stopped.");
        return;
    }
    let mut body = region(ui, "panel_recent", list, Layout::top_down(Align::Min));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut body, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for name in info.recent {
            let path = Path::new(name);
            // Where it was left off, if it was.
            let left_off = info.resume.iter().find(|entry| entry.path == *name).map(|entry| format!("at {}", format_time(entry.seconds)));
            let time = left_off.as_deref().map(|text| one_line(ui, text, Text::Caption.regular(), c.text_3, 90.0));
            let time_width = time.as_ref().map_or(0.0, |time| time.size().x + S2);
            let lead = |ui: &Ui, at: egui::Pos2, _pointed: bool| icons::paint(ui.painter(), file_icon(path), at, 16.0, colors(ui).text_3);
            let (response, _) = item(ui, &display_name(path), false, |_| S3 + time_width, lead);
            if let Some(time) = time {
                put(ui.painter(), pos2(response.rect.right() - S3, response.rect.center().y), Align2::RIGHT_CENTER, time);
            }
            if response.on_hover_text(name).clicked() && info.can_play {
                actions.push(Action::OpenFiles(vec![path.to_path_buf()]));
            }
        }
    });
}

/// The panel, in `rect`.
pub fn show(ui: &mut Ui, rect: Rect, info: &PanelInfo<'_>, channels: &mut Channels) -> Vec<Action> {
    let mut actions = Vec::new();
    let c = colors(ui);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.surface);
    ui.painter().vline(rect.left() + 0.5, rect.y_range(), Stroke::new(1.0, c.line));
    let inner = Rect::from_min_max(pos2(rect.left() + 1.0, rect.top()), rect.max);

    // The two tabs and the way out.
    let head = Rect::from_min_max(pos2(inner.left() + S3, inner.top() + S3), pos2(inner.right() - S2, inner.top() + S3 + IB));
    let mut tabs = region(ui, "panel_tabs", Rect::from_min_max(head.min, pos2(head.right() - IB - S2, head.bottom())), Layout::top_down(Align::Min));
    const TABS: [Tab; 3] = [Tab::Next, Tab::Recent, Tab::Links];
    let chosen = TABS.iter().position(|tab| *tab == info.tab);
    if let Some(tab) = segmented(&mut tabs, &["Up next", "Recent", "Links"], chosen, 3, true).and_then(|index| TABS.get(index)) {
        actions.push(Action::ShowTab(*tab));
    }
    let close = IconButton::new(Icon::Close).quiet().on_surface().put(ui, Rect::from_min_max(pos2(head.right() - IB, head.top()), head.max), Id::unique("panel_close"));
    if tip(close, "Close the panel", Some("L")).clicked() {
        actions.push(Action::TogglePlaylistPanel);
    }

    let tools = Rect::from_min_max(pos2(inner.left() + S2, head.bottom() + S2), pos2(inner.right() - S2, head.bottom() + S2 + 32.0));
    let foot_height = if info.tab == Tab::Next { 6.0 + 40.0 + 6.0 } else { 0.0 };
    let foot = Rect::from_min_max(pos2(inner.left(), (inner.bottom() - foot_height).max(tools.bottom())), inner.max);
    let list = Rect::from_min_max(pos2(inner.left() + S2, tools.bottom() + S1 + 2.0), pos2(inner.right() - S2, foot.top() - 2.0));
    if list.height() > 0.0 {
        match info.tab {
            Tab::Next => up_next(ui, tools, list, foot, info, &mut actions),
            Tab::Recent => recent(ui, tools, list, info, &mut actions),
            Tab::Links => links::panel(ui, Rect::from_min_max(tools.min, list.max), channels, info.can_play, &mut actions),
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::{Lead, count_words, display_name, is_sound, lead_for};
    use std::path::Path;

    #[test]
    fn a_file_that_could_not_be_opened_is_not_called_playing() {
        let (good, bad) = (Path::new("a/good.mkv"), Path::new("a/bad.mkv"));
        assert_eq!(lead_for(good, true, None), Lead::Playing);
        assert_eq!(lead_for(bad, true, Some("a/bad.mkv")), Lead::Failed);
        assert_eq!(lead_for(good, true, Some("a/bad.mkv")), Lead::Playing, "the next file plays");
        assert_eq!(lead_for(bad, false, Some("a/bad.mkv")), Lead::Number);
    }

    #[test]
    fn files_are_called_by_their_name_and_sound_is_told_from_film() {
        assert_eq!(display_name(Path::new("a b/Holiday (2024).mkv")), "Holiday (2024).mkv");
        assert!(is_sound(Path::new("Evening Piano.FLAC")));
        assert!(!is_sound(Path::new("holiday.mp4")));
        assert!(!is_sound(Path::new("mp3")));
        assert_eq!(count_words(1), "1 file");
        assert_eq!(count_words(6), "6 files");
    }
}
