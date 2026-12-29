//! What the user can ask for. The controls bar, keyboard shortcuts, drag-and-drop and the file
//! dialog all produce `Action`s; `App` is the only place that turns them into `Player` calls.
use std::path::PathBuf;

use crate::media_keys::Key;
use super::playlist_panel::Tab;
use super::popover::Page;
use super::sleep::SleepChoice;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Pick files in the system dialog; they replace the playlist and the first one plays.
    OpenDialog,
    /// Pick files in the system dialog; they are appended to the playlist.
    AddDialog,
    /// Replace the playlist with these files and play the first.
    OpenFiles(Vec<PathBuf>),
    /// Files were dropped on the window. `shift`: Shift was held (add instead of replace).
    Dropped { files: Vec<PathBuf>, folders: Vec<PathBuf>, subtitle: Option<PathBuf>, shift: bool },
    /// Answer to the "add or replace?" bar after a drop.
    DropAdd,
    DropReplace,
    DropCancel,
    /// Append files to the playlist (plays the first one if nothing is playing).
    AddFiles(Vec<PathBuf>),
    /// Pick a subtitle file in the system dialog and show it.
    SubtitleDialog,
    /// "Find subtitles online..." in the Subtitles popover.
    OnlineFind,
    /// Show the box for pasting the SubDL key.
    OnlineKey,
    /// Keep what was pasted into that box.
    OnlineKeySave,
    /// The user agreed to the privacy note.
    OnlineAgree,
    /// Search again in another language (a SubDL code).
    OnlineLanguage(String),
    /// Download the result with this index and load it.
    OnlineUse(usize),
    OnlineClose,
    /// Switch "Tell me when a new version is out" on or off.
    ToggleUpdateCheck,
    /// "Check now" on the Updates page.
    CheckForUpdate,
    /// "Update now", and "Restart and update" once it is downloaded.
    UpdateNow,
    OpenReleasePage,
    DismissUpdate,
    /// Show this subtitle file (loaded from disk).
    LoadSubtitle(PathBuf),
    /// `None` = automatic.
    SelectAudio(Option<i64>),
    /// `None` = subtitles off.
    SelectSubtitle(Option<i64>),
    /// Row actions carry the path they were drawn for, so a list that changed in the same frame
    /// (a drop, a file ending) cannot make them hit the wrong row.
    PlayIndex { index: usize, path: PathBuf },
    Next,
    Prev,
    RemoveAt { index: usize, path: PathBuf },
    MoveItem { from: usize, to: usize, path: PathBuf },
    ClearPlaylist,
    /// Ask whether to forget the recent files and every resume position.
    ClearHistory,
    /// The answers to that question.
    ClearHistoryYes,
    ClearHistoryNo,
    ToggleShuffle,
    CycleRepeat,
    /// Turn "play the next file in the folder" on or off.
    ToggleNextInFolder,
    SetSleep(SleepChoice),
    TogglePlaylistPanel,
    /// "Up next", "Recent" or "Links" in the playlist panel.
    ShowTab(Tab),
    /// Show the window a link is pasted into, close it, or open what is in it.
    LinkBox,
    LinkClose,
    LinkOpen,
    /// The channel at this place in the channel list.
    PlayChannel(usize),
    /// Show this page of a popover; `None` closes the popover.
    ShowPage(Option<Page>),
    /// Use this theme: one that comes with the app, or a file from the themes folder.
    SetTheme(String),
    /// Show the themes folder in the file manager (it is made first, with an example in it).
    OpenThemesFolder,
    /// The red strip's close button.
    DismissNotice,
    TogglePause,
    Stop,
    SeekTo(f64),
    SeekBy(f64),
    SetVolume(f64),
    /// Playback speed (0.25..=4.0).
    SetSpeed(f64),
    /// One step faster (`true`) or slower along [`SPEEDS`].
    StepSpeed(bool),
    /// Shift the subtitles later (positive) or earlier (negative) by this many seconds.
    SubtitleDelayBy(f64),
    SubtitleDelayReset,
    /// Subtitle text size as a factor (1.0 = normal), from the slider.
    SetSubtitleScale(f64),
    SubtitleScaleReset,
    VolumeBy(f64),
    ToggleMute,
    ToggleFullscreen,
    ExitFullscreen,
    /// The small window that stays on top, on or off.
    ToggleMini,
    /// Sound, picture, chapter and repeat controls (see `extras.rs`).
    Extra(super::extras::Extra),
}

pub use crate::media::{SUBTITLE_EXTENSIONS, VIDEO_EXTENSIONS, is_subtitle_file};

/// The speeds offered on the Speed page and stepped through with `[` and `]`.
pub const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

/// Subtitle delay step for the buttons and the G/H keys, in seconds.
pub const SUBTITLE_DELAY_STEP: f64 = 0.1;

/// `value + delta`, rounded to one decimal so that repeated steps do not drift (0.1 + 0.2 ...).
pub fn step_tenths(value: f64, delta: f64) -> f64 {
    ((value + delta) * 10.0).round() / 10.0
}

/// A shift as a number for a readout: `0.0`, `+0.3`, `−1.0` (with a real minus sign).
pub fn shift_number(seconds: f64) -> String {
    if seconds.abs() < 0.05 {
        "0.0".to_owned()
    } else if seconds < 0.0 {
        format!("\u{2212}{:.1}", -seconds)
    } else {
        format!("+{seconds:.1}")
    }
}

/// A shift in words: `in step`, `0.3 s earlier`, `1.0 s later`.
pub fn shift_words(seconds: f64) -> String {
    if seconds.abs() < 0.05 {
        "in step".to_owned()
    } else {
        format!("{:.1} s {}", seconds.abs(), if seconds < 0.0 { "earlier" } else { "later" })
    }
}

/// The next speed up (`faster`) or down from `current`; stays at the ends.
pub fn step_speed(current: f64, faster: bool) -> f64 {
    let eps = 1e-6;
    if faster {
        SPEEDS.iter().copied().find(|&s| s > current + eps).unwrap_or(current)
    } else {
        SPEEDS.iter().rev().copied().find(|&s| s < current - eps).unwrap_or(current)
    }
}

/// `1×`, `1.5×`, `0.25×`.
pub fn speed_label(speed: f64) -> String {
    let text = format!("{speed:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}\u{d7}")
}

pub fn is_normal_speed(speed: f64) -> bool {
    (speed - 1.0).abs() < 1e-6
}

/// The languages files usually name, by the three-letter codes (ISO 639-2, both spellings where
/// there are two) and the two-letter ones. A code that is not here is shown as it is.
const LANGUAGES: &[(&str, &str)] = &[
    ("ara", "Arabic"), ("ar", "Arabic"), ("ben", "Bengali"), ("bn", "Bengali"), ("bul", "Bulgarian"), ("bg", "Bulgarian"),
    ("cat", "Catalan"), ("ca", "Catalan"), ("chi", "Chinese"), ("zho", "Chinese"), ("zh", "Chinese"), ("cze", "Czech"),
    ("ces", "Czech"), ("cs", "Czech"), ("dan", "Danish"), ("da", "Danish"), ("dut", "Dutch"), ("nld", "Dutch"), ("nl", "Dutch"),
    ("eng", "English"), ("en", "English"), ("est", "Estonian"), ("et", "Estonian"), ("fin", "Finnish"), ("fi", "Finnish"),
    ("fre", "French"), ("fra", "French"), ("fr", "French"), ("ger", "German"), ("deu", "German"), ("de", "German"),
    ("gre", "Greek"), ("ell", "Greek"), ("el", "Greek"), ("heb", "Hebrew"), ("he", "Hebrew"), ("hin", "Hindi"), ("hi", "Hindi"),
    ("hrv", "Croatian"), ("hr", "Croatian"), ("hun", "Hungarian"), ("hu", "Hungarian"), ("ind", "Indonesian"), ("id", "Indonesian"),
    ("ita", "Italian"), ("it", "Italian"), ("jpn", "Japanese"), ("ja", "Japanese"), ("kor", "Korean"), ("ko", "Korean"),
    ("lav", "Latvian"), ("lv", "Latvian"), ("lit", "Lithuanian"), ("lt", "Lithuanian"), ("may", "Malay"), ("msa", "Malay"),
    ("ms", "Malay"), ("nor", "Norwegian"), ("nob", "Norwegian"), ("no", "Norwegian"), ("nb", "Norwegian"), ("per", "Persian"),
    ("fas", "Persian"), ("fa", "Persian"), ("pol", "Polish"), ("pl", "Polish"), ("por", "Portuguese"), ("pt", "Portuguese"),
    ("rum", "Romanian"), ("ron", "Romanian"), ("ro", "Romanian"), ("rus", "Russian"), ("ru", "Russian"), ("slo", "Slovak"),
    ("slk", "Slovak"), ("sk", "Slovak"), ("slv", "Slovenian"), ("sl", "Slovenian"), ("spa", "Spanish"), ("es", "Spanish"),
    ("srp", "Serbian"), ("sr", "Serbian"), ("swe", "Swedish"), ("sv", "Swedish"), ("tam", "Tamil"), ("ta", "Tamil"),
    ("tel", "Telugu"), ("te", "Telugu"), ("tha", "Thai"), ("th", "Thai"), ("tur", "Turkish"), ("tr", "Turkish"),
    ("ukr", "Ukrainian"), ("uk", "Ukrainian"), ("urd", "Urdu"), ("ur", "Urdu"), ("vie", "Vietnamese"), ("vi", "Vietnamese"),
];

/// The language a file gives for a track, in words (`eng` is `English`). `und` means the file does not know.
fn language_name(code: &str) -> Option<String> {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("und") {
        return None;
    }
    let known = LANGUAGES.iter().find(|(known, _)| known.eq_ignore_ascii_case(code));
    Some(known.map_or_else(|| code.to_owned(), |(_, name)| (*name).to_owned()))
}

/// What a track is called in a list: `English`, `English, Commentary`, `Commentary`, or `Track 3`.
pub fn track_name(track: &rust_vp_player::Track) -> String {
    let language = track.lang.as_deref().and_then(language_name);
    let title = track.title.as_deref().map(str::trim).filter(|title| !title.is_empty());
    match (language, title) {
        // A title that only repeats the language adds nothing.
        (Some(language), Some(title)) if title.eq_ignore_ascii_case(&language) => language,
        (Some(language), Some(title)) => format!("{language}, {title}"),
        (Some(language), None) => language,
        (None, Some(title)) => title.to_owned(),
        (None, None) => format!("Track {}", track.id),
    }
}

/// The names of `tracks` as a list shows them: tracks that would read the same are numbered
/// ("English", "English (2)"), so that it can be seen which one is chosen.
pub fn track_names(tracks: &[rust_vp_player::Track]) -> Vec<String> {
    let plain: Vec<(String, Option<String>)> = tracks.iter().map(|track| (track_name(track), track_detail(track))).collect();
    plain
        .iter()
        .enumerate()
        .map(|(index, entry)| match plain[..index].iter().filter(|earlier| *earlier == entry).count() {
            0 => entry.0.clone(),
            earlier => format!("{} ({})", entry.0, earlier + 1),
        })
        .collect()
}

/// A track in a word, for where there is little room: its language, else as in [`track_name`].
pub fn track_short(track: &rust_vp_player::Track) -> String {
    track.lang.as_deref().and_then(language_name).unwrap_or_else(|| track_name(track))
}

/// The small grey text beside a track: how it is stored (`AC-3`, `SRT`). `None` when the file does not say.
pub fn track_detail(track: &rust_vp_player::Track) -> Option<String> {
    let codec = track.codec.as_deref().map(str::trim).filter(|codec| !codec.is_empty())?;
    let known = match codec.to_ascii_lowercase().as_str() {
        "ac3" => "AC-3",
        "eac3" => "E-AC-3",
        "truehd" => "TrueHD",
        "subrip" | "srt" => "SRT",
        "hdmv_pgs_subtitle" | "pgssub" => "PGS",
        "dvd_subtitle" | "dvdsub" => "DVD",
        "mov_text" => "Text",
        "webvtt" => "WebVTT",
        _ => return Some(codec.to_ascii_uppercase().chars().take(12).collect()),
    };
    Some(known.to_owned())
}

/// Where a position fraction (0..=1) lands in a file of `duration` seconds.
/// `duration == 0.0` means unknown (player contract), which gives 0.
pub fn fraction_to_seconds(fraction: f32, duration: f64) -> f64 {
    if duration > 0.0 && duration.is_finite() { f64::from(fraction).clamp(0.0, 1.0) * duration } else { 0.0 }
}

/// Seek-bar dragging: while the pointer is down we only *preview* the position; one seek is sent when
/// it is released (dozens of seeks per second would make the picture stutter).
/// Returns `(new preview, seek to send in seconds)`.
pub fn seek_commit(preview: Option<f32>, pointer_down: bool, duration: f64) -> (Option<f32>, Option<f64>) {
    match preview {
        // Never seek to the very end: that would finish the file at once.
        Some(fraction) if !pointer_down => {
            let latest = (duration - 1.0).max(0.0);
            (None, Some(fraction_to_seconds(fraction, duration).min(latest)))
        }
        other => (other, None),
    }
}

/// What a media key does. Windows has separate play and pause keys, so each only acts when it
/// would change something (a single play/pause key arrives as whichever of the two applies).
pub fn media_key_action(key: Key, paused: bool) -> Option<Action> {
    match key {
        Key::Play => paused.then_some(Action::TogglePause),
        Key::Pause => (!paused).then_some(Action::TogglePause),
        Key::Stop => Some(Action::Stop),
        Key::Next => Some(Action::Next),
        Key::Previous => Some(Action::Prev),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, Key, SUBTITLE_DELAY_STEP, fraction_to_seconds, is_normal_speed, is_subtitle_file, media_key_action, seek_commit, shift_number,
        shift_words, speed_label, step_speed, step_tenths, track_detail, track_name, track_names,
    };
    use rust_vp_player::Track;
    use std::path::Path;

    fn track(id: i64, lang: Option<&str>, title: Option<&str>, codec: Option<&str>) -> Track {
        Track {
            id,
            title: title.map(str::to_owned),
            lang: lang.map(str::to_owned),
            codec: codec.map(str::to_owned),
            selected: false,
        }
    }

    #[test]
    fn tracks_are_named_in_words() {
        assert_eq!(track_name(&track(2, Some("eng"), Some("Commentary"), Some("aac"))), "English, Commentary");
        assert_eq!(track_name(&track(1, Some("fra"), None, None)), "French");
        assert_eq!(track_name(&track(1, Some("FRE"), Some("French"), None)), "French", "a title that repeats the language");
        assert_eq!(track_name(&track(3, None, Some("Director"), None)), "Director");
        assert_eq!(track_name(&track(4, Some(""), Some(""), Some(""))), "Track 4");
        assert_eq!(track_name(&track(5, Some("und"), None, None)), "Track 5", "\"und\" means the file does not know");
        assert_eq!(track_name(&track(6, Some("tlh"), None, None)), "tlh", "an unknown code is shown as it is");
    }

    #[test]
    fn tracks_that_read_the_same_are_numbered() {
        let english = || track(1, Some("eng"), None, Some("subrip"));
        let tracks = [english(), track(2, Some("fra"), None, None), english(), track(4, Some("eng"), None, Some("ass")), english()];
        // The third "English" is another kind of subtitle: the list shows that beside it.
        assert_eq!(track_names(&tracks), ["English", "French", "English (2)", "English", "English (3)"]);
        assert!(track_names(&[]).is_empty());
    }

    #[test]
    fn the_way_a_track_is_stored_reads_well() {
        assert_eq!(track_detail(&track(1, None, None, Some("ac3"))).as_deref(), Some("AC-3"));
        assert_eq!(track_detail(&track(1, None, None, Some("subrip"))).as_deref(), Some("SRT"));
        assert_eq!(track_detail(&track(1, None, None, Some("aac"))).as_deref(), Some("AAC"));
        assert_eq!(track_detail(&track(1, None, None, Some(""))), None);
        assert_eq!(track_detail(&track(1, None, None, None)), None);
        let long = track_detail(&track(1, None, None, Some(&"x".repeat(300)))).expect("a codec");
        assert_eq!(long.chars().count(), 12, "a silly codec name cannot push the list apart");
    }

    #[test]
    fn speed_steps_walk_the_list_and_stop_at_the_ends() {
        assert_eq!(step_speed(1.0, true), 1.25);
        assert_eq!(step_speed(1.0, false), 0.75);
        assert_eq!(step_speed(4.0, true), 4.0);
        assert_eq!(step_speed(0.25, false), 0.25);
        assert_eq!(step_speed(1.1, true), 1.25, "an odd speed goes to the next one up");
        assert_eq!(step_speed(1.1, false), 1.0);
    }

    #[test]
    fn speeds_read_naturally() {
        assert_eq!(speed_label(1.0), "1\u{d7}");
        assert_eq!(speed_label(1.5), "1.5\u{d7}");
        assert_eq!(speed_label(0.25), "0.25\u{d7}");
        assert_eq!(speed_label(2.0), "2\u{d7}");
        assert!(is_normal_speed(1.0) && !is_normal_speed(1.25));
    }

    #[test]
    fn subtitle_files_are_recognised_by_extension_in_any_case() {
        assert!(is_subtitle_file(Path::new("movie.SRT")));
        assert!(is_subtitle_file(Path::new("movie.idx")));
        assert!(is_subtitle_file(Path::new("a b/movie.en.ass")));
        assert!(!is_subtitle_file(Path::new("movie.mkv")));
        assert!(!is_subtitle_file(Path::new("srt")));
    }

    #[test]
    fn dragging_previews_without_seeking() {
        assert_eq!(seek_commit(Some(0.25), true, 100.0), (Some(0.25), None));
    }

    #[test]
    fn releasing_sends_exactly_one_seek() {
        assert_eq!(seek_commit(Some(0.25), false, 100.0), (None, Some(25.0)));
        assert_eq!(seek_commit(None, false, 100.0), (None, None));
    }

    #[test]
    fn no_preview_means_nothing_happens() {
        assert_eq!(seek_commit(None, true, 100.0), (None, None));
    }

    #[test]
    fn seeking_to_the_end_stops_just_before_it() {
        assert_eq!(seek_commit(Some(1.0), false, 100.0), (None, Some(99.0)));
        assert_eq!(seek_commit(Some(1.0), false, 0.5), (None, Some(0.0)));
    }

    #[test]
    fn unknown_duration_never_restarts_the_file() {
        // duration 0.0 = unknown: a commit must not turn into a seek to 0 (use `can_seek` first).
        assert_eq!(seek_commit(Some(0.7), false, 0.0), (None, Some(0.0)));
    }

    #[test]
    fn fraction_maps_onto_duration() {
        assert_eq!(fraction_to_seconds(0.5, 200.0), 100.0);
        assert_eq!(fraction_to_seconds(1.5, 200.0), 200.0);
        assert_eq!(fraction_to_seconds(-1.0, 200.0), 0.0);
    }

    #[test]
    fn unknown_duration_gives_zero() {
        assert_eq!(fraction_to_seconds(0.5, 0.0), 0.0);
        assert_eq!(fraction_to_seconds(0.5, f64::NAN), 0.0);
    }

    #[test]
    fn subtitle_steps_do_not_drift_and_labels_read_well() {
        let mut d = 0.0;
        for _ in 0..3 {
            d = step_tenths(d, SUBTITLE_DELAY_STEP);
        }
        assert_eq!(d, 0.3, "0.1 + 0.1 + 0.1 must be exactly 0.3 after rounding");
        assert_eq!(step_tenths(1.0, -0.1), 0.9);
        assert_eq!(shift_number(0.3), "+0.3");
        assert_eq!(shift_number(-1.0), "\u{2212}1.0");
        assert_eq!(shift_number(0.01), "0.0");
        assert_eq!(shift_words(-0.3), "0.3 s earlier");
        assert_eq!(shift_words(1.0), "1.0 s later");
        assert_eq!(shift_words(0.0), "in step");
    }

    #[test]
    fn play_and_pause_keys_never_do_the_opposite() {
        assert!(matches!(media_key_action(Key::Play, true), Some(Action::TogglePause)));
        assert!(media_key_action(Key::Play, false).is_none());
        assert!(matches!(media_key_action(Key::Pause, false), Some(Action::TogglePause)));
        assert!(media_key_action(Key::Pause, true).is_none());
        assert!(matches!(media_key_action(Key::Next, true), Some(Action::Next)));
    }
}
