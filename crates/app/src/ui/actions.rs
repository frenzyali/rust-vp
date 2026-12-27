//! What the user can ask for. The controls bar, keyboard shortcuts, drag-and-drop and the file
//! dialog all produce `Action`s; `App` is the only place that turns them into `Player` calls.
use std::path::PathBuf;

use crate::media_keys::Key;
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
    /// "Find subtitles online..." in the Subtitles menu.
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
    /// "Check now" in the Updates menu.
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
    /// Forget the recent files and every resume position.
    ClearHistory,
    ToggleShuffle,
    CycleRepeat,
    /// Turn "play the next file in the folder" on or off.
    ToggleNextInFolder,
    SetSleep(SleepChoice),
    TogglePlaylistPanel,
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
    /// Make subtitle text bigger (positive) or smaller (negative) by this factor step.
    SubtitleScaleBy(f64),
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

/// The speeds offered in the Speed menu and stepped through with `[` and `]`.
pub const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

/// Subtitle delay step for the menu and the G/H keys, in seconds.
pub const SUBTITLE_DELAY_STEP: f64 = 0.1;
/// Subtitle size step for the menu.
pub const SUBTITLE_SCALE_STEP: f64 = 0.1;

/// `value + delta`, rounded to one decimal so that repeated steps do not drift (0.1 + 0.2 ...).
pub fn step_tenths(value: f64, delta: f64) -> f64 {
    ((value + delta) * 10.0).round() / 10.0
}

/// Shows a delay such as `+0.3 s` or `-1.0 s` (`0.0 s` when there is none).
pub fn delay_label(seconds: f64) -> String {
    if seconds.abs() < 0.05 { "0.0 s".to_owned() } else { format!("{seconds:+.1} s") }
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

/// `1x`, `1.5x`, `0.25x`.
pub fn speed_label(speed: f64) -> String {
    let text = format!("{speed:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}x")
}

/// Menu text for a track: `"eng - Commentary"`, `"eng"`, `"Commentary"`, or `"Track 3"`.
pub fn track_label(track: &rust_vp_player::Track) -> String {
    let lang = track.lang.as_deref().filter(|l| !l.is_empty());
    let title = track.title.as_deref().filter(|t| !t.is_empty());
    let name = match (lang, title) {
        (Some(l), Some(t)) => format!("{l} - {t}"),
        (Some(x), None) | (None, Some(x)) => x.to_owned(),
        (None, None) => format!("Track {}", track.id),
    };
    let name = shorten(&name, MAX_TRACK_NAME);
    match track.codec.as_deref().filter(|c| !c.is_empty()) {
        Some(codec) => format!("{}: {name} ({codec})", track.id),
        None => format!("{}: {name}", track.id),
    }
}

/// Longest track name shown in a menu; more would make the menu as wide as the screen.
const MAX_TRACK_NAME: usize = 60;

/// Cuts `text` to at most `max` characters, ending with an ellipsis when it was cut.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}...", cut.trim_end())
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
    use super::{SUBTITLE_DELAY_STEP, SUBTITLE_SCALE_STEP, delay_label, fraction_to_seconds, is_subtitle_file, seek_commit, speed_label, step_speed, step_tenths, track_label, Action, Key, media_key_action};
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
    fn track_labels_use_what_the_file_knows() {
        assert_eq!(track_label(&track(2, Some("eng"), Some("Commentary"), Some("aac"))), "2: eng - Commentary (aac)");
        assert_eq!(track_label(&track(1, Some("fra"), None, None)), "1: fra");
        assert_eq!(track_label(&track(3, None, Some("Director"), None)), "3: Director");
        assert_eq!(track_label(&track(4, Some(""), Some(""), Some(""))), "4: Track 4");
    }

    #[test]
    fn a_very_long_track_title_is_cut_short() {
        let long = "x".repeat(300);
        let label = track_label(&track(2, Some("eng"), Some(&long), Some("aac")));
        assert!(label.chars().count() < 90, "{label}");
        assert!(label.contains("...") && label.ends_with("(aac)"));
        let accents = track_label(&track(1, None, Some(&"é".repeat(100)), None));
        assert!(accents.contains("..."), "cutting by characters never splits one");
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
        assert_eq!(speed_label(1.0), "1x");
        assert_eq!(speed_label(1.5), "1.5x");
        assert_eq!(speed_label(0.25), "0.25x");
        assert_eq!(speed_label(2.0), "2x");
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
        assert_eq!(step_tenths(1.0, -SUBTITLE_SCALE_STEP), 0.9);
        assert_eq!(delay_label(0.3), "+0.3 s");
        assert_eq!(delay_label(-1.0), "-1.0 s");
        assert_eq!(delay_label(0.0), "0.0 s");
        assert_eq!(delay_label(0.01), "0.0 s");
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
