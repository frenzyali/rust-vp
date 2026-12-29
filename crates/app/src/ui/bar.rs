//! The bar under the picture: a thin seek line across the top, and under it one row of icon
//! buttons. Play, sound and the time sit at the left; open, subtitles, playlist, controls, mini
//! player and fullscreen at the right. Whatever is not at its normal setting (speed, a sleep
//! timer, a section that repeats) shows as a small chip, as far as there is room.
//!
//! It shows the player's real state and returns what the user asked for.
use std::time::Instant;

use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Ui, Vec2, pos2, vec2};
use rust_vp_player::{PlaybackState, VOLUME_MAX};

use super::actions::{Action, is_normal_speed, seek_commit, speed_label};
use super::icons::Icon;
use super::popover::Page;
use super::sleep::Sleep;
use super::theme::{BAR_H, IB, S1, S2, S3, SEEK_ZONE, Text};
use super::widgets::{self, IconButton, colors, tip};

/// Height of the mini player's bar, and of the strip of it that is the seek line.
pub const MINI_BAR_H: f32 = 46.0;
const MINI_SEEK_ZONE: f32 = 10.0;

/// `m:ss`, or `h:mm:ss` from one hour up. Unknown/negative/NaN counts as zero.
pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 { seconds as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// What the bar remembers between frames.
#[derive(Default)]
pub struct BarState {
    /// Position (0..=1) shown while the user drags on the seek line; the real seek is sent on release.
    pub seek_preview: Option<f32>,
    /// Set every frame while the pointer is over (or dragging on) the seek line.
    pub hover: Option<SeekHover>,
    /// Set by the app every frame: where chapters start.
    pub chapter_marks: Vec<f64>,
    /// Set by the app every frame: the start of the section to repeat, and its end once that is set.
    pub section: Option<(f64, Option<f64>)>,
    /// Where the buttons that open the two popovers are: a press on one of them is that button's
    /// business, not "a press outside the popover".
    pub popover_buttons: Vec<Rect>,
}

/// Where the pointer is on the seek line, for the picture preview above it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeekHover {
    /// The moment under the pointer.
    pub seconds: f64,
    /// Where to centre the preview horizontally, and the top edge of the bar (screen points).
    pub x: f32,
    pub bar_top: f32,
}

/// The moment under the pointer at `x` on a line spanning `left..right` (clamped to the video).
pub fn seconds_at(x: f32, left: f32, right: f32, duration: f64) -> f64 {
    if !x.is_finite() || right.partial_cmp(&left) != Some(std::cmp::Ordering::Greater) || duration.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return 0.0;
    }
    f64::from(((x - left) / (right - left)).clamp(0.0, 1.0)) * duration
}

/// What the bar needs to know besides the player's state.
pub struct BarInfo<'a> {
    /// `None` when the player could not start.
    pub state: Option<&'a PlaybackState>,
    /// There is more than one file to go to: show previous and next.
    pub has_list: bool,
    /// The page of the popover that is open.
    pub page: Option<Page>,
    pub panel_open: bool,
    /// A subtitle track is showing.
    pub subtitles_on: bool,
    pub sleep: Sleep,
    pub fullscreen: bool,
}

/// The seek line fills `zone`, `inset` away from its two ends.
fn seek_line(ui: &Ui, zone: Rect, inset: f32, st: &PlaybackState, bar: &mut BarState, actions: &mut Vec<Action>) {
    // duration == 0.0 means "unknown / nothing loaded" (player contract).
    let can_seek = st.file.is_some() && st.duration > 0.0;
    let (left, right) = (zone.left() + inset, zone.right() - inset);
    bar.hover = None;
    // No keyboard focus: the arrow keys are shortcuts of the whole window.
    let response = ui.interact(zone, Id::unique("seek_line"), if can_seek { Sense::CLICK | Sense::DRAG } else { Sense::hover() });
    let down = can_seek && response.is_pointer_button_down_on();
    if can_seek {
        if (down || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
            && right > left
        {
            bar.seek_preview = Some(((pointer.x - left) / (right - left)).clamp(0.0, 1.0));
        }
        // While the pointer is down the place is only shown; one seek is sent when it is let go.
        let (preview, to_send) = seek_commit(bar.seek_preview, down, st.duration);
        bar.seek_preview = preview;
        actions.extend(to_send.map(Action::SeekTo));
        if (response.hovered() || down)
            && let Some(pointer) = ui.input(|i| i.pointer.latest_pos())
        {
            bar.hover = Some(SeekHover { seconds: seconds_at(pointer.x, left, right, st.duration), x: pointer.x.clamp(left, right.max(left)), bar_top: zone.top() });
        }
    } else {
        // Stopped or a new file mid-drag: drop the preview instead of seeking to 0.
        bar.seek_preview = None;
    }
    if !ui.is_rect_visible(zone) || right <= left {
        return;
    }

    let c = colors(ui);
    let painter = ui.painter();
    let fraction_of = |seconds: f64| if st.duration > 0.0 { (seconds / st.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let played = bar.seek_preview.unwrap_or_else(|| fraction_of(st.position));
    let hot = bar.hover.is_some();
    let half = if hot { 2.5 } else { 1.5 };
    let y = zone.center().y;
    let x_at = |fraction: f32| left + (right - left) * fraction;
    // Up to the pointer the line is lighter, so that it shows where a click would go.
    let ahead = bar.hover.filter(|_| !down).map(|hover| fraction_of(hover.seconds)).filter(|ahead| *ahead > played);
    let section = bar.section.and_then(|(start, end)| end.map(|end| (fraction_of(start), fraction_of(end))));

    // Chapters cut the line into pieces with a small gap between them.
    let mut cuts: Vec<f32> = vec![0.0];
    if st.duration > 0.0 {
        let mut starts: Vec<f32> = bar.chapter_marks.iter().filter(|start| **start > 0.0 && **start < st.duration).map(|start| fraction_of(*start)).collect();
        starts.sort_by(f32::total_cmp);
        for start in starts {
            // Chapters closer together than a few points would only make noise.
            if cuts.last().is_some_and(|last| x_at(start) - x_at(*last) >= 6.0) && x_at(1.0) - x_at(start) >= 6.0 {
                cuts.push(start);
            }
        }
    }
    cuts.push(1.0);
    let last_piece = cuts.len() - 2;
    for (index, piece) in cuts.windows(2).enumerate() {
        let piece_left = x_at(piece[0]) + if index == 0 { 0.0 } else { 1.0 };
        let piece_right = x_at(piece[1]) - if index == last_piece { 0.0 } else { 1.0 };
        let part = |from: f32, to: f32, color| {
            let (from, to) = (x_at(from).max(piece_left), x_at(to).min(piece_right));
            if to > from {
                // Round where the part reaches an end of its piece, square where it stops inside it.
                let round = |at_end: bool| if at_end { 3 } else { 0 };
                let (west, east) = (round(from <= piece_left), round(to >= piece_right));
                let corners = CornerRadius { nw: west, sw: west, ne: east, se: east };
                painter.rect_filled(Rect::from_min_max(pos2(from, y - half), pos2(to, y + half)), corners, color);
            }
        };
        part(0.0, 1.0, c.rail);
        if let Some(ahead) = ahead {
            part(0.0, ahead, c.text_3);
        }
        part(0.0, played, c.accent);
        if let Some((start, end)) = section {
            part(start, end, c.mark);
        }
    }
    // Only the start of a section is set: a small mark where it is.
    if let Some((start, None)) = bar.section {
        let x = x_at(fraction_of(start));
        painter.rect_filled(Rect::from_min_max(pos2(x - 1.0, zone.top() + 1.0), pos2(x + 1.0, zone.bottom() - 1.0)), CornerRadius::same(1), c.mark);
    }
    if hot && can_seek {
        painter.circle_filled(pos2(x_at(played), y), 6.5, c.knob);
    }
}

/// The time played and the whole length, as laid-out text.
fn time_text(ui: &Ui, st: &PlaybackState, bar: &BarState) -> std::sync::Arc<egui::Galley> {
    let c = colors(ui);
    let shown = bar.seek_preview.map_or(st.position, |fraction| f64::from(fraction) * st.duration);
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat { font_id: Text::Caption.regular(), color, ..Default::default() };
    // Room that a digit leaves at its right is given to what comes after it.
    let mut carry = 0.0;
    steady(ui, &mut job, &format_time(shown), &format(c.text), &mut carry);
    steady(ui, &mut job, &format!(" / {}", format_time(st.duration)), &format(c.text_3), &mut carry);
    job.wrap.max_width = f32::INFINITY;
    ui.painter().layout_job(job)
}

/// Adds `text` to `job` with every digit in the middle of a slot as wide as the widest one. The
/// digits of the font are not equally wide, and the time must not push what stands after it about
/// as it counts. `carry` is the room still owed to the right of the last letter.
fn steady(ui: &Ui, job: &mut egui::text::LayoutJob, text: &str, format: &egui::TextFormat, carry: &mut f32) {
    let scale = ui.pixels_per_point();
    // Text is laid out on whole pixels: so is the room, or rounding would differ from digit to digit.
    let widths: Vec<f32> = ui.fonts_mut(|fonts| ('0'..='9').map(|digit| (fonts.glyph_width(&format.font_id, digit) * scale).round()).collect());
    let slot = widths.iter().copied().fold(0.0, f32::max);
    let mut letters = [0; 4];
    for letter in text.chars() {
        let room = letter.to_digit(10).and_then(|digit| widths.get(digit as usize)).map_or(0.0, |width| slot - width);
        let before = (room / 2.0).floor();
        job.append(letter.encode_utf8(&mut letters), (*carry + before) / scale, format.clone());
        *carry = room - before;
    }
}

fn sound_icon(st: &PlaybackState) -> Icon {
    if st.muted || st.volume < 0.5 {
        Icon::Mute
    } else if st.volume < 50.0 {
        Icon::VolumeLow
    } else {
        Icon::Volume
    }
}

/// A row of controls inside `rect`, starting from the left or from the right.
fn row(ui: &mut Ui, name: &str, rect: Rect, from_right: bool) -> Ui {
    let layout = if from_right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
    let mut row = widgets::region(ui, name, rect, layout);
    row.spacing_mut().item_spacing = vec2(2.0, 0.0);
    row
}

/// The bar, in `rect` (which is [`BAR_H`] high).
pub fn show(ui: &mut Ui, rect: Rect, info: &BarInfo<'_>, bar: &mut BarState) -> Vec<Action> {
    let mut actions = Vec::new();
    let c = colors(ui);
    let default = PlaybackState::default();
    let st = info.state.unwrap_or(&default);
    let has_player = info.state.is_some();
    let loaded = st.file.is_some();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.bg);

    let zone = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + SEEK_ZONE));
    seek_line(ui, zone, S3, st, bar, &mut actions);

    let area = Rect::from_min_max(pos2(rect.left() + S2, zone.bottom()), pos2(rect.right() - S2, rect.bottom() - 3.0));
    // What fits, in order of importance: the buttons always (the window cannot be made narrower
    // than they need), then the time, the chips, and last the volume slider (the wheel and the
    // arrow keys change the volume too).
    // Fullscreen has neither a mini player nor room for the playlist panel.
    let right_buttons = if info.fullscreen { 4.0 } else { 6.0 };
    let right_width = right_buttons * IB + (right_buttons - 1.0) * 2.0;
    let left_buttons = if info.has_list { 3.0 } else { 1.0 };
    let left_width = 44.0 + left_buttons * (IB + 2.0);
    let mut spare = area.width() - right_width - left_width - S3;
    let time = loaded.then(|| time_text(ui, st, bar)).filter(|time| {
        let needs = S1 + time.size().x + S2;
        let fits = spare >= needs;
        if fits {
            spare -= needs;
        }
        fits
    });
    let now = Instant::now();
    let mut chips: Vec<(Icon, String, Page)> = Vec::new();
    if has_player && !is_normal_speed(st.speed) {
        chips.push((Icon::Speed, speed_label(st.speed), Page::Speed));
    }
    match (st.loop_range, bar.section) {
        (Some((start, end)), _) => chips.push((Icon::Repeat, format!("{} to {}", format_time(start), format_time(end)), Page::Section)),
        (None, Some((start, _))) => chips.push((Icon::Repeat, format!("from {}", format_time(start)), Page::Section)),
        (None, None) => {}
    }
    match info.sleep {
        Sleep::Off => {}
        Sleep::At { .. } => chips.push((Icon::Sleep, info.sleep.left(now).unwrap_or_default(), Page::Sleep)),
        Sleep::EndOfFile => chips.push((Icon::Sleep, "End of file".to_owned(), Page::Sleep)),
    }
    chips.retain(|(_, words, _)| {
        let words = widgets::one_line(ui, words, Text::Caption.strong(), c.text, f32::INFINITY);
        let needs = widgets::chip_width(words.size().x) + S1 + 2.0;
        let fits = spare >= needs;
        if fits {
            spare -= needs;
        }
        fits
    });
    let slider = spare >= 72.0 + S2;
    // A tooltip would sit where the popover is.
    let tips = info.page.is_none();
    let named = |response: egui::Response, text: &str, key: Option<&str>| if tips { tip(response, text, key) } else { response };

    // ---- left: play, previous and next, sound, time
    let mut left = row(ui, "bar_left", area, false);
    let play = IconButton::new(if st.paused || !loaded { Icon::Play } else { Icon::Pause }).sized(IB, 24.0).wide(44.0).enabled(loaded).show(&mut left);
    if named(play, if st.paused { "Play" } else { "Pause" }, Some("Space")).clicked() {
        actions.push(Action::TogglePause);
    }
    if info.has_list {
        if named(IconButton::new(Icon::Previous).enabled(has_player).show(&mut left), "Previous", Some("P")).clicked() {
            actions.push(Action::Prev);
        }
        if named(IconButton::new(Icon::Next).enabled(has_player).show(&mut left), "Next", Some("N")).clicked() {
            actions.push(Action::Next);
        }
    }
    let mute = IconButton::new(sound_icon(st)).enabled(has_player).show(&mut left);
    if named(mute, if st.muted { "Sound on" } else { "Mute" }, Some("M")).clicked() {
        actions.push(Action::ToggleMute);
    }
    if slider {
        // Muted, the slider shows no sound; moving it brings the sound back.
        let mut fraction = if st.muted { 0.0 } else { (st.volume / VOLUME_MAX) as f32 };
        let response = widgets::slider(&mut left, 72.0, &mut fraction, false, Some((100.0 / VOLUME_MAX) as f32), has_player);
        if response.changed() {
            actions.push(Action::SetVolume((f64::from(fraction) * VOLUME_MAX).round()));
            if st.muted {
                actions.push(Action::ToggleMute);
            }
        }
        named(response, &format!("Volume {:.0}%", st.volume), None);
        left.add_space(S2 - 2.0);
    }
    if let Some(time) = time {
        left.add_space(S1 - 2.0);
        let (time_rect, _) = left.allocate_exact_size(time.size(), Sense::hover());
        widgets::put(left.painter(), time_rect.left_center(), Align2::LEFT_CENTER, time);
    }

    // ---- right: fullscreen, mini, controls, playlist, subtitles, open (laid out from the right)
    let mut right = row(ui, "bar_right", area, true);
    let fullscreen = IconButton::new(if info.fullscreen { Icon::FullscreenExit } else { Icon::Fullscreen }).show(&mut right);
    let (words, key) = if info.fullscreen { ("Leave fullscreen", "Esc") } else { ("Fullscreen", "F") };
    if named(fullscreen, words, Some(key)).clicked() {
        actions.push(Action::ToggleFullscreen);
    }
    if !info.fullscreen && named(IconButton::new(Icon::Mini).show(&mut right), "Mini player", Some("T")).clicked() {
        actions.push(Action::ToggleMini);
    }
    let controls_open = info.page.is_some_and(|page| !page.is_subtitles());
    let controls = IconButton::new(Icon::Controls).open(controls_open).show(&mut right);
    let controls_rect = controls.rect;
    if named(controls, "Controls", None).clicked() {
        actions.push(Action::ShowPage((!controls_open).then_some(Page::Controls)));
    }
    if !info.fullscreen && named(IconButton::new(Icon::Playlist).on(info.panel_open).show(&mut right), "Playlist", Some("L")).clicked() {
        actions.push(Action::TogglePlaylistPanel);
    }
    let subtitles_open = info.page.is_some_and(Page::is_subtitles);
    let subtitles = IconButton::new(Icon::Subtitles).on(info.subtitles_on).open(subtitles_open).enabled(loaded).show(&mut right);
    let subtitles_rect = subtitles.rect;
    if named(subtitles, "Subtitles", None).clicked() {
        actions.push(Action::ShowPage((!subtitles_open).then_some(Page::Subtitles)));
    }
    if named(IconButton::new(Icon::Open).enabled(has_player).show(&mut right), "Open files", Some("Ctrl+O")).clicked() {
        actions.push(Action::OpenDialog);
    }
    bar.popover_buttons = vec![controls_rect, subtitles_rect];
    // The chips, from the right. A click on one turns to its page (or away from it).
    right.add_space(S1);
    for (icon, words, page) in chips.iter().rev() {
        let chip = widgets::chip(&mut right, *icon, words);
        bar.popover_buttons.push(chip.rect);
        if chip.clicked() {
            actions.push(Action::ShowPage((info.page != Some(*page)).then_some(*page)));
        }
        right.add_space(S1 - 2.0);
    }
    actions
}

/// The few controls that fit over the mini player, in `rect` (which is [`MINI_BAR_H`] high).
pub fn show_mini(ui: &mut Ui, rect: Rect, state: Option<&PlaybackState>, bar: &mut BarState) -> Vec<Action> {
    const BUTTON: f32 = 32.0;
    let mut actions = Vec::new();
    let c = colors(ui);
    let default = PlaybackState::default();
    let st = state.unwrap_or(&default);
    let loaded = st.file.is_some();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.bg);
    bar.popover_buttons.clear();

    let zone = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + MINI_SEEK_ZONE));
    seek_line(ui, zone, S2, st, bar, &mut actions);

    let area = Rect::from_min_max(pos2(rect.left() + S1, zone.bottom()), pos2(rect.right() - S1, rect.bottom() - 2.0));
    let button = |icon: Icon| IconButton::new(icon).sized(BUTTON, 20.0);
    let mut left = row(ui, "mini_left", area, false);
    let play = button(if st.paused || !loaded { Icon::Play } else { Icon::Pause }).enabled(loaded).show(&mut left);
    if tip(play, if st.paused { "Play" } else { "Pause" }, Some("Space")).clicked() {
        actions.push(Action::TogglePause);
    }
    let mute = button(sound_icon(st)).enabled(state.is_some()).show(&mut left);
    if tip(mute, if st.muted { "Sound on" } else { "Mute" }, Some("M")).clicked() {
        actions.push(Action::ToggleMute);
    }
    if loaded {
        let time = time_text(ui, st, bar);
        // Only when there is room beside the three buttons.
        if area.width() >= 3.0 * (BUTTON + 2.0) + S1 + time.size().x + S2 {
            left.add_space(S1 - 2.0);
            let (time_rect, _) = left.allocate_exact_size(time.size(), Sense::hover());
            widgets::put(left.painter(), time_rect.left_center(), Align2::LEFT_CENTER, time);
        }
    }
    let mut right = row(ui, "mini_right", area, true);
    if tip(button(Icon::Expand).show(&mut right), "Back to full size", Some("T")).clicked() {
        actions.push(Action::ToggleMini);
    }
    actions
}

/// The space the bar needs: all of `full`'s width at its bottom.
pub fn place(full: Rect, mini: bool) -> Rect {
    let height = if mini { MINI_BAR_H } else { BAR_H };
    Rect::from_min_size(pos2(full.left(), full.bottom() - height), Vec2::new(full.width(), height))
}

#[cfg(test)]
mod tests {
    use super::{format_time, seconds_at};

    #[test]
    fn formats_minutes_and_hours() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3600.0), "1:00:00");
        assert_eq!(format_time(7384.0), "2:03:04");
    }

    #[test]
    fn nonsense_counts_as_zero() {
        assert_eq!(format_time(-5.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(f64::INFINITY), "0:00");
    }

    #[test]
    fn the_moment_under_the_pointer_follows_the_line() {
        assert_eq!(seconds_at(50.0, 0.0, 100.0, 200.0), 100.0);
        assert_eq!(seconds_at(-5.0, 0.0, 100.0, 200.0), 0.0, "left of the line is the start");
        assert_eq!(seconds_at(500.0, 0.0, 100.0, 200.0), 200.0, "right of the line is the end");
        assert_eq!(seconds_at(10.0, 5.0, 5.0, 200.0), 0.0, "a line with no width");
        assert_eq!(seconds_at(10.0, 0.0, 100.0, 0.0), 0.0, "unknown duration");
        assert_eq!(seconds_at(f32::NAN, 0.0, 100.0, 200.0), 0.0);
    }
}
