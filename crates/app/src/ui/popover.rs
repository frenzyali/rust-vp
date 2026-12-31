//! The two popovers above the bar. "Subtitles" lists the subtitle tracks; "Controls" holds
//! everything that is not needed all the time: four tiles and a few rows, each of which opens a
//! page of its own in the same place. Nothing ever opens a second floating menu.
//!
//! A page only shows state and returns [`Action`]s; it changes nothing itself.
use std::time::Instant;

use egui::{Align2, Context, Frame, Id, Margin, Pos2, Rect, Ui, Vec2};
use rust_vp_player::{Chapter, PlaybackState, RtxStatus, SUBTITLE_SCALE_MAX, SUBTITLE_SCALE_MIN, Track};

use super::actions::{Action, SPEEDS, SUBTITLE_DELAY_STEP, is_normal_speed, shift_number, shift_words, speed_label, track_detail, track_names, track_short};
use super::bar::format_time;
use super::extras::{self, Extra, SHAPES, ZOOMS};
use super::icons::Icon;
use super::sleep::{Sleep, SleepChoice};
use super::theme::{BUILT_IN, POP_W, R_POP, S2, S3, Text};
use super::themes::ThemeFile;
use super::widgets::{self, Button, Head, Row, Step, Tile, colors, field, hairline, note, segmented, stepper};

/// A page of a popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    /// The first page of "Controls".
    Controls,
    Speed,
    Audio,
    Picture,
    Sleep,
    Chapters,
    /// Repeat a section.
    Section,
    Updates,
    Theme,
    /// The first page of "Subtitles".
    Subtitles,
    /// Size and timing of the subtitles.
    SubtitleTuning,
}

impl Page {
    /// It belongs to the Subtitles button (every other page belongs to Controls).
    pub fn is_subtitles(self) -> bool {
        matches!(self, Self::Subtitles | Self::SubtitleTuning)
    }

    /// Where the back arrow goes; `None` for the two first pages.
    fn parent(self) -> Option<Self> {
        match self {
            Self::Controls | Self::Subtitles => None,
            Self::SubtitleTuning => Some(Self::Subtitles),
            _ => Some(Self::Controls),
        }
    }
}

/// What the pages show.
pub struct PopoverInfo<'a> {
    /// `None` when the player could not start.
    pub state: Option<&'a PlaybackState>,
    pub audio: &'a [Track],
    /// "Automatic" was chosen for the audio.
    pub audio_auto: bool,
    pub subtitles: &'a [Track],
    pub chapters: &'a [Chapter],
    /// Start of a section whose end is not set yet.
    pub section_start: Option<f64>,
    /// The hardware decoder in use (such as "d3d11va"); `None` = the processor decodes.
    pub hardware: Option<&'a str>,
    /// Whether RTX upscaling is happening, or why not.
    pub rtx: RtxStatus,
    pub sleep: Sleep,
    /// "Tell me when a new version is out" is on.
    pub update_check: bool,
    /// The theme in use: what the settings call it, and its name.
    pub theme: &'a str,
    pub theme_name: &'a str,
    /// The user's own theme files.
    pub themes: &'a [ThemeFile],
    pub has_themes_folder: bool,
    /// A SubDL key has been saved.
    pub has_key: bool,
}

fn go(actions: &mut Vec<Action>, page: Page) {
    actions.push(Action::ShowPage(Some(page)));
}

/// The same room at the sides as a [`field`], for a control without a name above it.
fn padded<R>(ui: &mut Ui, top: i8, bottom: i8, contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().inner_margin(Margin { left: S3 as i8, right: S3 as i8, top, bottom }).show(ui, contents).inner
}

/// What the Picture tile says, and whether that is the normal picture.
fn picture_summary(st: &PlaybackState) -> (String, bool) {
    if st.fill {
        return ("Fill the window".to_owned(), false);
    }
    if let Some(aspect) = st.aspect {
        let name = SHAPES.iter().find(|(_, ratio)| (ratio - aspect).abs() < 0.001).map_or("Other shape", |(name, _)| name);
        return (name.to_owned(), false);
    }
    if (st.zoom - 1.0).abs() > 0.001 {
        return (format!("Zoom {:.0}%", st.zoom * 100.0), false);
    }
    ("Whole picture".to_owned(), true)
}

/// The section that repeats, in a few words.
fn section_summary(st: &PlaybackState, start: Option<f64>) -> String {
    match (st.loop_range, start) {
        (Some((from, to)), _) => format!("{} to {}", format_time(from), format_time(to)),
        (None, Some(from)) => format!("from {}", format_time(from)),
        (None, None) => "Off".to_owned(),
    }
}

/// A length in words: `45 s`, `1 min 30 s`, `2 min`.
fn length_words(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    match (total / 60, total % 60) {
        (0, seconds) => format!("{seconds} s"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

fn controls(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let has_player = info.state.is_some();
    let loaded = st.file.is_some();
    let normal_speed = is_normal_speed(st.speed);
    let speed = if normal_speed { "Normal".to_owned() } else { speed_label(st.speed) };
    // What is not as usual comes first; else what is heard.
    let changed_audio = st.clear_voices || st.audio_delay.abs() >= 0.05;
    let audio = if st.clear_voices {
        "Clear voices".to_owned()
    } else if changed_audio {
        format!("{} s", shift_number(st.audio_delay))
    } else {
        info.audio.iter().find(|track| track.selected).map_or_else(|| "Automatic".to_owned(), track_short)
    };
    let (picture, normal_picture) = picture_summary(st);
    let sleep = info.sleep.summary(Instant::now());
    let clicked = widgets::tiles(
        ui,
        &[
            Tile { icon: Icon::Speed, caption: "Speed", value: &speed, changed: !normal_speed, enabled: has_player },
            Tile { icon: Icon::Audio, caption: "Audio", value: &audio, changed: changed_audio, enabled: has_player },
            Tile { icon: Icon::Picture, caption: "Picture", value: &picture, changed: !normal_picture, enabled: has_player },
            Tile { icon: Icon::Sleep, caption: "Sleep", value: &sleep, changed: info.sleep != Sleep::Off, enabled: has_player },
        ],
    );
    if let Some(page) = clicked.and_then(|index| [Page::Speed, Page::Audio, Page::Picture, Page::Sleep].get(index)) {
        go(actions, *page);
    }
    // Only for a file that has chapters.
    if !info.chapters.is_empty() {
        let playing = extras::chapter_at(info.chapters, st.position).map(|index| extras::chapter_name(info.chapters, index)).unwrap_or_default();
        if Row::new("Chapters").lead(Icon::Chapters).value(&playing).trail(Icon::Right).show(ui).clicked() {
            go(actions, Page::Chapters);
        }
    }
    let section = section_summary(st, info.section_start);
    if Row::new("Repeat a section").lead(Icon::Repeat).value(&section).trail(Icon::Right).enabled(loaded).show(ui).clicked() {
        go(actions, Page::Section);
    }
    if Row::new("Save picture").lead(Icon::Camera).key("C").enabled(loaded && st.video_size.is_some()).show(ui).clicked() {
        actions.push(Action::Extra(Extra::SavePicture));
    }
    hairline(ui);
    if Row::new("Theme").lead(Icon::Theme).value(info.theme_name).trail(Icon::Right).show(ui).clicked() {
        go(actions, Page::Theme);
    }
    if Row::new("Updates").lead(Icon::Update).value(crate::update::CURRENT).trail(Icon::Right).show(ui).clicked() {
        go(actions, Page::Updates);
    }
    if Row::new("Stop and close the file").lead(Icon::Stop).enabled(loaded).show(ui).clicked() {
        actions.push(Action::Stop);
        actions.push(Action::ShowPage(None));
    }
}

fn speed(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let labels: Vec<String> = SPEEDS.iter().map(|speed| speed_label(*speed)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let chosen = SPEEDS.iter().position(|speed| (st.speed - speed).abs() < 1e-6);
    let clicked = padded(ui, S2 as i8, 10, |ui| segmented(ui, &labels, chosen, 5, info.state.is_some()));
    if let Some(speed) = clicked.and_then(|index| SPEEDS.get(index)) {
        actions.push(Action::SetSpeed(*speed));
    }
    note(ui, "Keys: [ slower, ] faster, = normal. The speed is remembered.");
}

/// A shift of whole seconds with Shift held, else of a tenth.
fn shift_step(ui: &Ui) -> f64 {
    if ui.input(|i| i.modifiers.shift) { 1.0 } else { SUBTITLE_DELAY_STEP }
}

fn audio(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let loaded = st.file.is_some();
    if loaded {
        if Row::new("Automatic").checked(info.audio_auto).show(ui).clicked() {
            actions.push(Action::SelectAudio(None));
        }
        for (track, name) in info.audio.iter().zip(track_names(info.audio)) {
            let detail = track_detail(track).unwrap_or_default();
            if Row::new(&name).value(&detail).checked(track.selected && !info.audio_auto).show(ui).clicked() {
                actions.push(Action::SelectAudio(Some(track.id)));
            }
        }
        hairline(ui);
    }
    if Row::new("Clear voices").sub("Quiet speech louder, loud scenes softer").toggle(st.clear_voices).show(ui).clicked() {
        actions.push(Action::Extra(Extra::ToggleClearVoices));
    }
    let step = shift_step(ui);
    let pressed = field(ui, "Sound timing", &shift_words(st.audio_delay), |ui| {
        stepper(ui, "Sound earlier", &shift_number(st.audio_delay), "s", "Sound later", loaded)
    });
    match pressed {
        Some(Step::Less) => actions.push(Action::Extra(Extra::AudioDelayBy(-step))),
        Some(Step::More) => actions.push(Action::Extra(Extra::AudioDelayBy(step))),
        None => {}
    }
    note(ui, "Lips and voice out of step? Move the sound. Hold Shift for whole seconds.");
}

/// What is said under the switch for RTX upscaling. It must only sound like it works when it does.
fn rtx_words(status: RtxStatus) -> Option<&'static str> {
    Some(match status {
        RtxStatus::Off => return None,
        RtxStatus::NotNeeded => "On. Starts when a video is shown larger than it is.",
        RtxStatus::Starting => "Asking the graphics card\u{2026}",
        RtxStatus::Active => "Working: the graphics card is sharpening this video.",
        RtxStatus::NoRtxCard => "Not working: this needs an NVIDIA RTX graphics card. Videos play as usual.",
        RtxStatus::OtherCardInUse => {
            "Not working: Windows runs rust-vp on another graphics card. Choose the NVIDIA card for it in Windows (Settings, System, Display, Graphics), then start rust-vp again."
        }
        RtxStatus::OffInDriver => {
            "Not working: the graphics card is not doing it. Open the NVIDIA app, go to System, then Video, and switch on Super Resolution. Then come back here."
        }
        RtxStatus::NotForThisVideo => "Not used for this video: it is HDR or has an unusual colour format.",
        RtxStatus::Failed => "Not working: it could not be started. The video plays as usual.",
        // The player may learn to say more.
        _ => "Not working. Videos play as usual.",
    })
}

fn picture(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let has_player = info.state.is_some();
    let loaded = st.file.is_some();
    let fit = field(ui, "Fit", "", |ui| segmented(ui, &["Whole picture", "Fill the window"], Some(usize::from(st.fill)), 2, has_player));
    if fit.is_some() {
        actions.push(Action::Extra(Extra::ToggleFill));
    }
    let mut shapes = vec!["As in file"];
    shapes.extend(SHAPES.iter().map(|(name, _)| *name));
    let chosen = match st.aspect {
        None => Some(0),
        Some(aspect) => SHAPES.iter().position(|(_, ratio)| (ratio - aspect).abs() < 0.001).map(|index| index + 1),
    };
    if let Some(index) = field(ui, "Shape", "", |ui| segmented(ui, &shapes, chosen.filter(|_| !st.fill), shapes.len(), loaded)) {
        actions.push(Action::Extra(Extra::SetShape(index.checked_sub(1).and_then(|index| SHAPES.get(index)).map(|(_, ratio)| *ratio))));
    }
    let zooms: Vec<String> = ZOOMS.iter().map(|zoom| format!("{:.0}%", zoom * 100.0)).collect();
    let zooms: Vec<&str> = zooms.iter().map(String::as_str).collect();
    let chosen = ZOOMS.iter().position(|zoom| (st.zoom - zoom).abs() < 0.001);
    if let Some(zoom) = field(ui, "Zoom", "", |ui| segmented(ui, &zooms, chosen, zooms.len(), loaded)).and_then(|index| ZOOMS.get(index)) {
        actions.push(Action::Extra(Extra::SetZoom(*zoom)));
    }
    note(ui, "Filling the window cuts off the edges, and is kept for later files.");
    note(ui, "Zoom is for black bars that are part of the film. Keys: A shape, Z zoom.");
    hairline(ui);
    // The player has it on Windows only.
    if cfg!(windows) {
        let row = Row::new("RTX upscaling").sub("Sharper picture when a small video fills a large window. Uses more power.");
        if row.toggle(st.rtx_upscaling).enabled(has_player).show(ui).clicked() {
            actions.push(Action::Extra(Extra::ToggleRtx));
        }
        if let Some(words) = rtx_words(info.rtx) {
            note(ui, words);
        }
        hairline(ui);
    }
    let has_picture = loaded && st.video_size.is_some();
    if Row::new("Save picture").lead(Icon::Camera).value("to Pictures, rust-vp").key("C").enabled(has_picture).show(ui).clicked() {
        actions.push(Action::Extra(Extra::SavePicture));
    }
    // "On the processor" only once playback has really started: the player reports the graphics
    // card a moment after loading.
    if has_picture && (info.hardware.is_some() || st.position >= 2.0) {
        match info.hardware {
            Some(_) => note(ui, "Decoding on the graphics card."),
            None => note(ui, "Decoding on the processor."),
        }
    }
}

fn sleep(ui: &mut Ui, info: &PopoverInfo<'_>, actions: &mut Vec<Action>) {
    let now = Instant::now();
    for choice in SleepChoice::ALL {
        let running = info.sleep.choice() == choice;
        let left = info.sleep.left(now).filter(|_| running).map(|left| format!("{left} left")).unwrap_or_default();
        if Row::new(&choice.label()).value(&left).checked(running).show(ui).clicked() {
            actions.push(Action::SetSleep(choice));
        }
    }
    note(ui, "Playback pauses when the time is up.");
}

fn chapters(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    // The page can still be open when the next file has none.
    if info.chapters.is_empty() {
        return note(ui, if st.file.is_some() { "This file has no chapters." } else { "Nothing is open." });
    }
    let playing = extras::chapter_at(info.chapters, st.position);
    for (index, chapter) in info.chapters.iter().enumerate() {
        let (when, name) = (format_time(chapter.start), extras::chapter_name(info.chapters, index));
        let now = playing == Some(index);
        let mut row = Row::new(&name).plain().when(&when).now(now);
        if now {
            row = row.trail(Icon::Bars);
        }
        if row.show(ui).clicked() {
            actions.push(Action::SeekTo(chapter.start));
        }
    }
    note(ui, "Keys: Page Up and Page Down.");
}

fn section(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let loaded = st.file.is_some();
    let unset = "\u{2013}:\u{2013}\u{2013}".to_owned();
    let (name, length, start, end) = match (st.loop_range, info.section_start) {
        (Some((from, to)), _) => ("Repeating", length_words(to - from), format_time(from), format_time(to)),
        (None, Some(from)) => ("The start is set", String::new(), format_time(from), unset),
        (None, None) => ("Nothing repeats", String::new(), unset.clone(), unset),
    };
    field(ui, name, &length, |ui| widgets::readouts(ui, &[(&start, "start"), (&end, "end")]));
    let any = st.loop_range.is_some() || info.section_start.is_some();
    padded(ui, 4, S2 as i8, |ui| {
        let width = (ui.available_width() - S2) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(S2, 0.0);
            if Button::new("Start here").width(width).enabled(loaded).show(ui).clicked() {
                actions.push(Action::Extra(Extra::SectionStart));
            }
            if Button::new("End here").width(width).enabled(loaded && info.section_start.is_some()).show(ui).clicked() {
                actions.push(Action::Extra(Extra::SectionEnd));
            }
        });
        ui.add_space(S2);
        if Button::new("Stop repeating").ghost().width(ui.available_width()).enabled(any).show(ui).clicked() {
            actions.push(Action::Extra(Extra::SectionClear));
        }
    });
    note(ui, "Key: B at the start, B at the end, B once more to stop.");
}

fn updates(ui: &mut Ui, info: &PopoverInfo<'_>, actions: &mut Vec<Action>) {
    let row = Row::new("Tell me when a new version is out").sub("Asks GitHub at most once a day, and only while this is on.").toggle(info.update_check);
    if row.show(ui).clicked() {
        actions.push(Action::ToggleUpdateCheck);
    }
    let check = padded(ui, 4, S2 as i8, |ui| Button::new("Check now").width(ui.available_width()).show(ui));
    if check.clicked() {
        actions.push(Action::CheckForUpdate);
    }
    note(ui, &format!("This version: {}", crate::update::CURRENT));
}

fn themes(ui: &mut Ui, info: &PopoverInfo<'_>, actions: &mut Vec<Action>) {
    for (id, name, look) in BUILT_IN {
        if Row::new(name).swatch(look.surface, look.line, look.accent).checked(info.theme == id).show(ui).clicked() {
            actions.push(Action::SetTheme(id.to_owned()));
        }
    }
    for file in info.themes {
        match &file.colors {
            Ok(look) => {
                if Row::new(&file.name).swatch(look.surface, look.line, look.accent).checked(info.theme == file.id).show(ui).clicked() {
                    actions.push(Action::SetTheme(file.id.clone()));
                }
            }
            // A file that cannot be used says why, in its place in the list.
            Err(why) => {
                Row::new(&file.id).lead(Icon::Warning).sub(&format!("Not offered: {why}.")).enabled(false).show(ui);
            }
        }
    }
    hairline(ui);
    if Row::new("Open the themes folder\u{2026}").trail(Icon::Open).enabled(info.has_themes_folder).show(ui).clicked() {
        actions.push(Action::OpenThemesFolder);
    }
    note(ui, "A theme is a small text file with 15 colours. The folder has one to copy and a note on how.");
}

fn subtitles(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let loaded = st.file.is_some();
    if Row::new("Off").checked(!info.subtitles.iter().any(|track| track.selected)).enabled(loaded).show(ui).clicked() {
        actions.push(Action::SelectSubtitle(None));
    }
    for (track, name) in info.subtitles.iter().zip(track_names(info.subtitles)) {
        let detail = track_detail(track).unwrap_or_default();
        if Row::new(&name).value(&detail).checked(track.selected).show(ui).clicked() {
            actions.push(Action::SelectSubtitle(Some(track.id)));
        }
    }
    hairline(ui);
    if Row::new("Load a subtitle file\u{2026}").trail(Icon::Upload).enabled(loaded).show(ui).clicked() {
        actions.push(Action::SubtitleDialog);
        actions.push(Action::ShowPage(None));
    }
    if Row::new("Find subtitles online\u{2026}").trail(Icon::Search).enabled(loaded).show(ui).clicked() {
        actions.push(Action::OnlineFind);
        actions.push(Action::ShowPage(None));
    }
    // Once a key is saved, searching no longer asks for one: this is the way back to it.
    if info.has_key && Row::new("Change the SubDL key\u{2026}").show(ui).clicked() {
        actions.push(Action::OnlineKey);
        actions.push(Action::ShowPage(None));
    }
}

/// How far along the text-size slider a size is, and back (to the nearest 5 %).
fn scale_fraction(scale: f64) -> f32 {
    ((scale - SUBTITLE_SCALE_MIN) / (SUBTITLE_SCALE_MAX - SUBTITLE_SCALE_MIN)).clamp(0.0, 1.0) as f32
}

fn fraction_scale(fraction: f32) -> f64 {
    let scale = SUBTITLE_SCALE_MIN + f64::from(fraction.clamp(0.0, 1.0)) * (SUBTITLE_SCALE_MAX - SUBTITLE_SCALE_MIN);
    (scale * 20.0).round() / 20.0
}

fn subtitle_tuning(ui: &mut Ui, info: &PopoverInfo<'_>, st: &PlaybackState, actions: &mut Vec<Action>) {
    let has_player = info.state.is_some();
    let step = shift_step(ui);
    let timing = if st.subtitle_delay.abs() < 0.05 { "in step".to_owned() } else { format!("shown {}", shift_words(st.subtitle_delay)) };
    let pressed = field(ui, "Timing", &timing, |ui| stepper(ui, "Heard it first", &shift_number(st.subtitle_delay), "s", "Read it first", has_player));
    match pressed {
        // The voice came first: the words are late, so show them earlier.
        Some(Step::Less) => actions.push(Action::SubtitleDelayBy(-step)),
        Some(Step::More) => actions.push(Action::SubtitleDelayBy(step)),
        None => {}
    }
    note(ui, "Words come after the voice? Press \u{201c}Heard it first\u{201d}. Keys: G and H. Hold Shift for whole seconds.");
    hairline(ui);
    let c = colors(ui);
    let percent = |scale: f64| format!("{:.0}%", scale * 100.0);
    let moved = field(ui, "Text size", &percent(st.subtitle_scale), |ui| {
        let mut fraction = scale_fraction(st.subtitle_scale);
        let width = ui.available_width();
        let changed = widgets::slider(ui, width, &mut fraction, true, None, has_player).changed();
        ui.horizontal(|ui| {
            widgets::label(ui, &percent(SUBTITLE_SCALE_MIN), Text::Caption.regular(), c.text_3);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::label(ui, &percent(SUBTITLE_SCALE_MAX), Text::Caption.regular(), c.text_3);
            });
        });
        changed.then(|| fraction_scale(fraction))
    });
    if let Some(scale) = moved.filter(|scale| (scale - st.subtitle_scale).abs() > 0.001) {
        actions.push(Action::SetSubtitleScale(scale));
    }
}

/// The top line of a page (the first page of Controls has none).
fn head(ui: &mut Ui, page: Page, st: &PlaybackState, actions: &mut Vec<Action>) {
    let head = match page {
        Page::Controls => return,
        Page::Subtitles => Head::new("Subtitles").action("Size and timing", None, Some(Icon::Right)),
        Page::SubtitleTuning => Head::new("Size and timing").back().action("Reset", Some(Icon::Reset), None),
        Page::Speed => Head::new("Speed").back().action("Normal", Some(Icon::Reset), None),
        Page::Audio => Head::new("Audio").back().action("Reset timing", Some(Icon::Reset), None),
        Page::Picture => Head::new("Picture").back().action("Reset", Some(Icon::Reset), None),
        Page::Sleep => Head::new("Sleep timer").back(),
        Page::Chapters => Head::new("Chapters").back(),
        Page::Section => Head::new("Repeat a section").back(),
        Page::Updates => Head::new("Updates").back(),
        Page::Theme => Head::new("Theme").back(),
    };
    let clicks = head.show(ui);
    if clicks.back
        && let Some(parent) = page.parent()
    {
        go(actions, parent);
    }
    if clicks.action {
        match page {
            Page::Subtitles => go(actions, Page::SubtitleTuning),
            Page::SubtitleTuning => actions.extend([Action::SubtitleDelayReset, Action::SubtitleScaleReset]),
            Page::Speed => actions.push(Action::SetSpeed(1.0)),
            Page::Audio => actions.push(Action::Extra(Extra::AudioDelayReset)),
            Page::Picture => {
                // Filling the window is remembered and can be on with nothing open; the other two
                // belong to a file.
                actions.extend(st.fill.then_some(Action::Extra(Extra::ToggleFill)));
                actions.extend([Action::Extra(Extra::SetShape(None)), Action::Extra(Extra::SetZoom(1.0))]);
            }
            _ => {}
        }
    }
}

/// Shows `page` with its bottom right corner at `anchor`, at most `max_height` high (a longer
/// page scrolls under its head). `buttons` are the places of the buttons that open and close
/// popovers themselves. Returns what the user asked for.
pub fn show(ctx: &Context, page: Page, anchor: Pos2, max_height: f32, info: &PopoverInfo<'_>, buttons: &[Rect]) -> Vec<Action> {
    let mut actions = Vec::new();
    let default = PlaybackState::default();
    let st = info.state.unwrap_or(&default);
    // One card per page: each remembers its own size, so that turning to a page puts it in the
    // right place at once.
    let id = Id::unique("popover").with(page);
    let ((), rect) = widgets::floating(ctx, id, Align2::RIGHT_BOTTOM, anchor, POP_W, R_POP, |ui| {
        let top = ui.cursor().top();
        head(ui, page, st, &mut actions);
        let room = (max_height - 2.0 * S2 - 2.0 - (ui.cursor().top() - top)).max(80.0);
        egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| match page {
            Page::Controls => controls(ui, info, st, &mut actions),
            Page::Speed => speed(ui, info, st, &mut actions),
            Page::Audio => audio(ui, info, st, &mut actions),
            Page::Picture => picture(ui, info, st, &mut actions),
            Page::Sleep => sleep(ui, info, &mut actions),
            Page::Chapters => chapters(ui, info, st, &mut actions),
            Page::Section => section(ui, info, st, &mut actions),
            Page::Updates => updates(ui, info, &mut actions),
            Page::Theme => themes(ui, info, &mut actions),
            Page::Subtitles => subtitles(ui, info, st, &mut actions),
            Page::SubtitleTuning => subtitle_tuning(ui, info, st, &mut actions),
        });
    });
    // A press anywhere else closes it.
    let pressed = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None });
    if pressed.is_some_and(|at| !rect.contains(at) && !buttons.iter().any(|button| button.contains(at))) {
        actions.push(Action::ShowPage(None));
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_leads_back_to_the_button_it_came_from() {
        let pages = [
            Page::Controls,
            Page::Speed,
            Page::Audio,
            Page::Picture,
            Page::Sleep,
            Page::Chapters,
            Page::Section,
            Page::Updates,
            Page::Theme,
            Page::Subtitles,
            Page::SubtitleTuning,
        ];
        for page in pages {
            let mut first = page;
            while let Some(parent) = first.parent() {
                first = parent;
            }
            assert_eq!(first.is_subtitles(), page.is_subtitles(), "{page:?}");
            assert!(matches!(first, Page::Controls | Page::Subtitles));
        }
    }

    #[test]
    fn the_text_size_slider_covers_the_whole_range_in_steps_of_five_percent() {
        assert_eq!(fraction_scale(0.0), SUBTITLE_SCALE_MIN);
        assert_eq!(fraction_scale(1.0), SUBTITLE_SCALE_MAX);
        assert_eq!(fraction_scale(scale_fraction(1.0)), 1.0);
        assert_eq!(fraction_scale(scale_fraction(1.3)), 1.3);
        assert_eq!(fraction_scale(0.5004), 1.65);
        assert_eq!(scale_fraction(99.0), 1.0);
    }

    #[test]
    fn rtx_upscaling_is_called_working_only_when_it_is() {
        let all = [
            RtxStatus::Off,
            RtxStatus::NotNeeded,
            RtxStatus::Starting,
            RtxStatus::Active,
            RtxStatus::NoRtxCard,
            RtxStatus::OtherCardInUse,
            RtxStatus::OffInDriver,
            RtxStatus::NotForThisVideo,
            RtxStatus::Failed,
        ];
        for status in all {
            let says_so = rtx_words(status).is_some_and(|words| words.starts_with("Working"));
            assert_eq!(says_so, status == RtxStatus::Active, "{status:?}");
        }
        assert!(rtx_words(RtxStatus::OffInDriver).is_some_and(|words| words.contains("NVIDIA app")));
    }

    #[test]
    fn summaries_read_in_plain_words() {
        let mut st = PlaybackState::default();
        assert_eq!(section_summary(&st, None), "Off");
        assert_eq!(section_summary(&st, Some(3130.0)), "from 52:10");
        st.loop_range = Some((3130.0, 3220.0));
        assert_eq!(section_summary(&st, None), "52:10 to 53:40");
        assert_eq!(length_words(90.0), "1 min 30 s");
        assert_eq!(length_words(45.2), "45 s");
        assert_eq!(length_words(120.0), "2 min");
    }
}
