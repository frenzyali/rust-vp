//! Settings that survive a restart: volume, mute, playback speed, subtitle size, shuffle/repeat,
//! recent files and where each file was left off (resume, with its subtitle shift). Stored as
//! JSON in `%APPDATA%\rust-vp\settings.json` (on other systems `$XDG_CONFIG_HOME` or `~/.config`).
//! A portable copy (see [`portable_dir`]) keeps it in `data\settings.json` beside the program.
//!
//! Reading never fails the app: a missing or damaged file just gives the defaults. Writing runs
//! on its own thread ([`Saver`]), so the window never waits for the disk.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use rust_vp_player::{SPEED_MAX, SPEED_MIN, AUDIO_DELAY_MAX, AUDIO_DELAY_MIN, SUBTITLE_DELAY_MAX, SUBTITLE_DELAY_MIN, SUBTITLE_SCALE_MAX, SUBTITLE_SCALE_MIN};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::playlist::Repeat;

/// How many recently opened files are remembered.
pub const MAX_RECENT: usize = 10;
/// How many files remember where they were left off.
pub const MAX_RESUME: usize = 100;
/// Resume positions closer than this to the start or the end of a file are not kept: 5 % of the
/// file, but at least 1 s and at most 10 s (so short clips work too).
fn edge_margin(duration: f64) -> f64 {
    (duration * 0.05).clamp(1.0, 10.0)
}

/// Whether two file paths name the same file for resume purposes. Windows ignores capitalisation
/// in file names (`C:\Videos\A.mkv` is `c:\videos\a.mkv`), so there it is ignored here too.
fn same_path(a: &str, b: &str) -> bool {
    same_path_with(a, b, cfg!(windows))
}

fn same_path_with(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

/// The keys this version knows. Anything else in the file (written by a newer version) is kept.
const KNOWN_KEYS: &[&str] =
    &["volume", "muted", "speed", "subtitle_scale", "clear_voices", "fill", "rtx_upscaling", "shuffle", "repeat", "next_in_folder", "recent", "resume", "window", "online_subtitles",
        "online_language", "subdl_key", "update_check", "update_checked", "update_latest", "theme"];

/// The theme a fresh installation starts with.
pub const DEFAULT_THEME: &str = "midnight";

/// What the `theme` setting may hold: the name of a theme that comes with the app, or the name of
/// one file in the themes folder. Never a path: a settings file must not be able to point anywhere else.
pub fn is_theme_id(id: &str) -> bool {
    (1..=80).contains(&id.chars().count())
        && id != "."
        && id != ".."
        && !id.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// Where one file was left off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResumeEntry {
    pub path: String,
    pub seconds: f64,
    /// How far the subtitles were shifted for this file, in seconds. Not written when it is 0,
    /// so a file whose subtitles were never moved looks the same as before.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub subtitle_delay: f64,
    /// How far the sound of this file was shifted.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub audio_delay: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// A number from the settings file, brought into the range the player takes (`normal` if it is
/// not a number at all).
fn in_range(value: f64, min: f64, max: f64, normal: f64) -> f64 {
    if value.is_finite() { value.clamp(min, max) } else { normal }
}

/// Where the window was (in points; `scale` is the pixels-per-point at that time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub maximized: bool,
}

fn one() -> f32 {
    1.0
}

impl WindowState {
    /// Numbers a window can really have (a damaged or hand-edited file can hold anything).
    pub fn is_sane(&self) -> bool {
        let finite = [self.x, self.y, self.width, self.height, self.scale].iter().all(|v| v.is_finite());
        finite
            && (200.0..=20000.0).contains(&self.width)
            && (150.0..=20000.0).contains(&self.height)
            && (-30000.0..=30000.0).contains(&self.x)
            && (-30000.0..=30000.0).contains(&self.y)
            && (0.25..=8.0).contains(&self.scale)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub volume: f64,
    pub muted: bool,
    /// Playback speed (1.0 = normal).
    pub speed: f64,
    /// Subtitle text size factor (1.0 = normal).
    pub subtitle_scale: f64,
    /// "Clear voices" is on.
    pub clear_voices: bool,
    /// The picture is cropped to fill the window.
    pub fill: bool,
    /// "RTX upscaling" is on (off until the user switches it on: it uses more power).
    pub rtx_upscaling: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// A file opened on its own is followed by the next one of its folder.
    pub next_in_folder: bool,
    /// Most recent first.
    pub recent: Vec<String>,
    /// Most recently updated first.
    pub resume: Vec<ResumeEntry>,
    /// Where the window was last time.
    pub window: Option<WindowState>,
    /// The user agreed to look for subtitles on the internet (asked once; off until then).
    pub online_subtitles: bool,
    /// Language code asked for in the online search (a SubDL code such as `EN`).
    pub online_language: String,
    /// The user's own SubDL key for the online search; empty = not given yet.
    pub subdl_key: String,
    /// "Tell me when a new version is out" (off until the user switches it on).
    pub update_check: bool,
    /// When the automatic check last ran (seconds since 1970).
    pub update_checked: u64,
    /// The newest release tag GitHub has answered with (such as `v0.2.0`), or empty.
    pub update_latest: String,
    /// The look: a theme that comes with the app (`midnight`, `forest`, `ember`, `paper`) or the
    /// name of a file in the themes folder (such as `sunset.json`).
    pub theme: String,
    /// Keys from a newer version of the app, written back unchanged.
    extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 100.0,
            muted: false,
            speed: 1.0,
            subtitle_scale: 1.0,
            clear_voices: false,
            fill: false,
            rtx_upscaling: false,
            shuffle: false,
            repeat: Repeat::Off,
            next_in_folder: true,
            recent: Vec::new(),
            resume: Vec::new(),
            window: None,
            online_subtitles: false,
            online_language: "EN".to_owned(),
            subdl_key: String::new(),
            update_check: false,
            update_checked: 0,
            update_latest: String::new(),
            theme: DEFAULT_THEME.to_owned(),
            extra: Map::new(),
        }
    }
}

impl Settings {
    /// Reads settings from parsed JSON, field by field: one wrong-typed field or one bad entry
    /// costs only itself, never the rest. `None` if the JSON is not an object at all.
    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let defaults = Self::default();
        let mut settings = Self {
            volume: object.get("volume").and_then(Value::as_f64).unwrap_or(defaults.volume),
            muted: object.get("muted").and_then(Value::as_bool).unwrap_or(defaults.muted),
            speed: object.get("speed").and_then(Value::as_f64).unwrap_or(defaults.speed),
            subtitle_scale: object.get("subtitle_scale").and_then(Value::as_f64).unwrap_or(defaults.subtitle_scale),
            clear_voices: object.get("clear_voices").and_then(Value::as_bool).unwrap_or(false),
            fill: object.get("fill").and_then(Value::as_bool).unwrap_or(false),
            rtx_upscaling: object.get("rtx_upscaling").and_then(Value::as_bool).unwrap_or(false),
            shuffle: object.get("shuffle").and_then(Value::as_bool).unwrap_or(defaults.shuffle),
            repeat: object
                .get("repeat")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or(defaults.repeat),
            next_in_folder: object.get("next_in_folder").and_then(Value::as_bool).unwrap_or(defaults.next_in_folder),
            recent: object
                .get("recent")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            resume: object
                .get("resume")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
                .unwrap_or_default(),
            window: object
                .get("window")
                .and_then(|v| serde_json::from_value::<WindowState>(v.clone()).ok())
                .filter(WindowState::is_sane),
            online_subtitles: object.get("online_subtitles").and_then(Value::as_bool).unwrap_or(defaults.online_subtitles),
            online_language: object
                .get("online_language")
                .and_then(Value::as_str)
                .filter(|code| (1..=8).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .map_or(defaults.online_language, str::to_owned),
            subdl_key: object.get("subdl_key").and_then(Value::as_str).and_then(crate::online::clean_key).unwrap_or_default(),
            update_check: object.get("update_check").and_then(Value::as_bool).unwrap_or(false),
            update_checked: object.get("update_checked").and_then(Value::as_u64).unwrap_or(0),
            update_latest: object
                .get("update_latest")
                .and_then(Value::as_str)
                .filter(|tag| crate::update::parse_version(tag).is_some())
                .unwrap_or_default()
                .to_owned(),
            theme: object.get("theme").and_then(Value::as_str).filter(|id| is_theme_id(id)).map_or(defaults.theme, str::to_owned),
            extra: object.iter().filter(|(k, _)| !KNOWN_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        };
        settings.sanitize();
        Some(settings)
    }

    fn to_json(&self) -> Value {
        let mut object = self.extra.clone();
        object.insert("volume".into(), self.volume.into());
        object.insert("muted".into(), self.muted.into());
        object.insert("speed".into(), self.speed.into());
        object.insert("subtitle_scale".into(), self.subtitle_scale.into());
        object.insert("clear_voices".into(), self.clear_voices.into());
        object.insert("fill".into(), self.fill.into());
        object.insert("rtx_upscaling".into(), self.rtx_upscaling.into());
        object.insert("shuffle".into(), self.shuffle.into());
        object.insert("repeat".into(), serde_json::to_value(self.repeat).unwrap_or(Value::Null));
        object.insert("next_in_folder".into(), self.next_in_folder.into());
        object.insert("recent".into(), self.recent.iter().cloned().map(Value::from).collect());
        object.insert("resume".into(), serde_json::to_value(&self.resume).unwrap_or(Value::Null));
        object.insert("online_subtitles".into(), self.online_subtitles.into());
        object.insert("online_language".into(), self.online_language.clone().into());
        object.insert("subdl_key".into(), self.subdl_key.clone().into());
        object.insert("update_check".into(), self.update_check.into());
        object.insert("update_checked".into(), self.update_checked.into());
        object.insert("update_latest".into(), self.update_latest.clone().into());
        object.insert("theme".into(), self.theme.clone().into());
        match &self.window {
            Some(window) => object.insert("window".into(), serde_json::to_value(window).unwrap_or(Value::Null)),
            None => object.remove("window"),
        };
        Value::Object(object)
    }

    /// Puts a file at the top of the recent list.
    pub fn add_recent(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(MAX_RECENT);
    }

    /// Takes a file off the recent list (it could not be opened).
    pub fn remove_recent(&mut self, path: &str) -> bool {
        let before = self.recent.len();
        self.recent.retain(|p| p != path);
        self.recent.len() != before
    }

    /// Forgets the recent files and every resume position.
    pub fn clear_history(&mut self) {
        self.recent.clear();
        self.resume.clear();
    }

    /// Where `path` was left off (and how its subtitles were shifted), if it was.
    pub fn resume_for(&self, path: &str) -> Option<&ResumeEntry> {
        self.resume.iter().find(|e| same_path(&e.path, path))
    }

    /// Notes the current position of `path`. Near the start or the end it forgets the file
    /// instead (nothing to resume). Returns whether anything changed.
    pub fn record_position(&mut self, path: &str, position: f64, duration: f64) -> bool {
        if !(duration.is_finite() && duration > 0.0 && position.is_finite()) {
            return false;
        }
        let margin = edge_margin(duration);
        if position < margin || position > duration - margin {
            return self.forget_position(path);
        }
        // A file that is already known keeps its subtitle shift when its place moves.
        let (mut subtitle_delay, mut audio_delay) = (0.0, 0.0);
        if let Some(index) = self.resume.iter().position(|e| same_path(&e.path, path)) {
            if (self.resume[index].seconds - position).abs() < 1.0 {
                return false;
            }
            let old = self.resume.remove(index);
            (subtitle_delay, audio_delay) = (old.subtitle_delay, old.audio_delay);
        }
        self.resume.insert(0, ResumeEntry { path: path.to_owned(), seconds: position, subtitle_delay, audio_delay });
        self.resume.truncate(MAX_RESUME);
        true
    }

    /// Notes how far the subtitles of `path` are shifted. The shift is kept together with the
    /// place the file was left off, so only for a file that has one (it goes when that goes).
    /// Returns whether anything changed.
    pub fn record_subtitle_delay(&mut self, path: &str, delay: f64) -> bool {
        let Some(entry) = self.resume.iter_mut().find(|e| same_path(&e.path, path)) else { return false };
        if !delay.is_finite() || (entry.subtitle_delay - delay).abs() < 0.001 {
            return false;
        }
        entry.subtitle_delay = delay;
        true
    }

    /// The same for the sound shift.
    pub fn record_audio_delay(&mut self, path: &str, delay: f64) -> bool {
        let Some(entry) = self.resume.iter_mut().find(|e| same_path(&e.path, path)) else { return false };
        if !delay.is_finite() || (entry.audio_delay - delay).abs() < 0.001 {
            return false;
        }
        entry.audio_delay = delay;
        true
    }

    /// Forgets where `path` was left off. Returns whether it was known.
    pub fn forget_position(&mut self, path: &str) -> bool {
        let before = self.resume.len();
        self.resume.retain(|e| !same_path(&e.path, path));
        self.resume.len() != before
    }

    /// Repairs values a hand-edited or damaged file could contain.
    fn sanitize(&mut self) {
        self.volume = in_range(self.volume, 0.0, 150.0, 100.0);
        self.speed = in_range(self.speed, SPEED_MIN, SPEED_MAX, 1.0);
        self.subtitle_scale = in_range(self.subtitle_scale, SUBTITLE_SCALE_MIN, SUBTITLE_SCALE_MAX, 1.0);
        self.recent.truncate(MAX_RECENT);
        self.resume.retain(|e| e.seconds.is_finite() && e.seconds >= 0.0);
        self.resume.truncate(MAX_RESUME);
        for entry in &mut self.resume {
            entry.subtitle_delay = in_range(entry.subtitle_delay, SUBTITLE_DELAY_MIN, SUBTITLE_DELAY_MAX, 0.0);
            entry.audio_delay = in_range(entry.audio_delay, AUDIO_DELAY_MIN, AUDIO_DELAY_MAX, 0.0);
        }
    }
}

/// The file beside the program that marks a portable copy (the zip download has it, the installer not).
const PORTABLE_MARKER: &str = "portable.txt";

/// The program's own folder, if this is a portable copy.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent().filter(|dir| is_portable(dir)).map(Path::to_path_buf)
}

fn is_portable(dir: &Path) -> bool {
    dir.join(PORTABLE_MARKER).is_file()
}

/// The settings file: `<config dir>/rust-vp/settings.json`, or `data/settings.json` in the folder of
/// a portable copy. Everything else the app keeps lies beside it.
pub fn config_file() -> Option<PathBuf> {
    if let Some(dir) = portable_dir() {
        return Some(dir.join("data").join("settings.json"));
    }
    // An empty or relative value (a broken environment) would put the file somewhere random.
    let usable = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = usable("APPDATA")
        .or_else(|| usable("XDG_CONFIG_HOME"))
        .or_else(|| usable("HOME").map(|home| home.join(".config")))?;
    Some(base.join("rust-vp").join("settings.json"))
}

/// What reading the settings file gave.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    /// `false` when the file exists but could not be understood and could not be put aside: the
    /// app must then not write settings this session, or it would destroy the user's file.
    pub saving_allowed: bool,
    /// Something to tell the user, if anything went wrong.
    pub problem: Option<String>,
}

impl Loaded {
    fn fresh() -> Self {
        Self { settings: Settings::default(), saving_allowed: true, problem: None }
    }

    fn unreadable(why: String) -> Self {
        Self {
            settings: Settings::default(),
            saving_allowed: false,
            problem: Some(format!("Could not read the settings file ({why}). Settings will not be saved this time.")),
        }
    }
}

/// Reads the settings. A missing file is normal. A file that exists but is unreadable switches
/// saving off; one that is damaged is renamed to `settings.json.bad` first, so the next save
/// can never destroy it.
pub fn load(path: &Path) -> Loaded {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::fresh(),
        Err(e) => return Loaded::unreadable(e.to_string()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        // Nothing in it to lose (an interrupted first write, for instance).
        return Loaded::fresh();
    }
    let parsed = serde_json::from_str::<Value>(text).ok().and_then(|v| Settings::from_json(&v));
    match parsed {
        Some(settings) => Loaded { settings, saving_allowed: true, problem: None },
        None => {
            let kept = path.with_extension("json.bad");
            match std::fs::rename(path, &kept) {
                Ok(()) => Loaded {
                    settings: Settings::default(),
                    saving_allowed: true,
                    problem: Some(format!("The settings file was damaged. It was kept as {} and defaults are used.", kept.display())),
                },
                Err(e) => Loaded::unreadable(format!("damaged, and could not be put aside: {e}")),
            }
        }
    }
}

/// Writes the settings through a temporary file (flushed to disk before the rename), so a crash
/// cannot leave half a file behind.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(&settings.to_json()).map_err(io::Error::other)?;
    let temp = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, path)
}

/// Writes settings on a background thread. Several quick changes are merged: only the newest
/// version is written.
pub struct Saver {
    sender: Option<Sender<Settings>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn start(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<Settings>();
        let thread = std::thread::spawn(move || {
            while let Ok(mut latest) = receiver.recv() {
                while let Ok(newer) = receiver.try_recv() {
                    latest = newer;
                }
                // A failed write (read-only disk, ...) must not disturb playback: settings are
                // a convenience.
                let _ = save(&path, &latest);
            }
        });
        Self { sender: Some(sender), thread: Some(thread) }
    }

    pub fn save(&self, settings: &Settings) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(settings.clone());
        }
    }
}

impl Drop for Saver {
    /// Waits for the last write, so nothing is lost when the app closes.
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-vp-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the temp dir");
        dir
    }

    fn write(dir: &Path, text: &[u8]) -> PathBuf {
        let file = dir.join("settings.json");
        std::fs::write(&file, text).expect("write the settings file");
        file
    }

    #[test]
    fn only_the_marker_file_makes_a_copy_portable() {
        let dir = temp_dir("portable");
        std::fs::create_dir_all(dir.join(PORTABLE_MARKER)).expect("a folder");
        assert!(!is_portable(&dir), "a folder is not the marker");
        std::fs::remove_dir(dir.join(PORTABLE_MARKER)).expect("removed");
        std::fs::write(dir.join(PORTABLE_MARKER), "").expect("written");
        assert!(is_portable(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sound_shift_is_kept_per_file_and_survives_a_new_place() {
        let mut s = Settings { clear_voices: true, fill: true, ..Settings::default() };
        assert!(!s.record_audio_delay("a.mkv", 0.4), "nothing is kept for this file yet");
        assert!(s.record_position("a.mkv", 300.0, 6000.0));
        assert!(s.record_audio_delay("a.mkv", 0.4) && s.record_subtitle_delay("a.mkv", 1.2));
        assert!(!s.record_audio_delay("a.mkv", f64::NAN));
        assert!(s.record_position("a.mkv", 400.0, 6000.0));
        let back = Settings::from_json(&s.to_json()).expect("an object");
        assert_eq!(back.resume_for("a.mkv").map(|e| (e.audio_delay, e.subtitle_delay)), Some((0.4, 1.2)));
        assert!(back.clear_voices && back.fill);
    }

    #[test]
    fn rtx_upscaling_is_off_until_switched_on_and_then_remembered() {
        let read = |text: &str| Settings::from_json(&serde_json::from_str(text).expect("JSON")).expect("an object");
        assert!(!read("{}").rtx_upscaling, "a settings file from an older version");
        assert!(!read(r#"{"rtx_upscaling": "yes"}"#).rtx_upscaling);
        let on = Settings { rtx_upscaling: true, ..Settings::default() };
        assert!(Settings::from_json(&on.to_json()).expect("an object").rtx_upscaling);
    }

    #[test]
    fn recent_files_are_unique_newest_first_and_capped() {
        let mut s = Settings::default();
        for i in 0..15 {
            s.add_recent(&format!("f{i}"));
        }
        s.add_recent("f10");
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], "f10");
        assert_eq!(s.recent.iter().filter(|p| *p == "f10").count(), 1);
        assert!(s.remove_recent("f10"));
        assert!(!s.remove_recent("f10"));
    }

    #[test]
    fn clearing_history_forgets_recent_files_and_positions_but_not_the_rest() {
        let mut s = Settings { volume: 70.0, ..Settings::default() };
        s.add_recent("a");
        s.record_position("a", 100.0, 1000.0);
        s.clear_history();
        assert!(s.recent.is_empty() && s.resume.is_empty());
        assert_eq!(s.volume, 70.0);
    }

    #[test]
    fn a_position_in_the_middle_is_remembered() {
        let mut s = Settings::default();
        assert!(s.record_position("a.mkv", 120.0, 3600.0));
        assert_eq!(s.resume_for("a.mkv").map(|e| e.seconds), Some(120.0));
        assert!(!s.record_position("a.mkv", 120.4, 3600.0), "less than a second apart is no change");
        assert!(s.record_position("a.mkv", 300.0, 3600.0));
        assert_eq!(s.resume.len(), 1);
    }

    #[test]
    fn the_start_and_the_end_are_not_worth_resuming() {
        let mut s = Settings::default();
        s.record_position("a.mkv", 600.0, 3600.0);
        assert!(s.record_position("a.mkv", 5.0, 3600.0), "back at the start: forget it");
        assert_eq!(s.resume_for("a.mkv"), None);
        s.record_position("a.mkv", 600.0, 3600.0);
        assert!(s.record_position("a.mkv", 3595.0, 3600.0), "nearly finished: forget it");
        assert_eq!(s.resume_for("a.mkv"), None);
    }

    #[test]
    fn a_subtitle_shift_is_kept_with_the_place_the_file_was_left_off() {
        let mut s = Settings::default();
        assert!(!s.record_subtitle_delay("a.mkv", 1.2), "nothing is kept for this file yet");
        s.record_position("a.mkv", 120.0, 3600.0);
        assert!(s.record_subtitle_delay("a.mkv", 1.2));
        assert!(!s.record_subtitle_delay("a.mkv", 1.2), "the same shift is no change");
        assert!(!s.record_subtitle_delay("a.mkv", f64::NAN), "nonsense changes nothing");
        assert!(s.record_position("a.mkv", 300.0, 3600.0));
        let kept = ResumeEntry { path: "a.mkv".into(), seconds: 300.0, subtitle_delay: 1.2, audio_delay: 0.0 };
        assert_eq!(s.resume_for("a.mkv"), Some(&kept), "the shift moves along with the place");
        assert!(s.record_subtitle_delay("a.mkv", 0.0), "the shift was taken back");
        assert_eq!(s.resume_for("a.mkv").map(|e| e.subtitle_delay), Some(0.0));
    }

    #[test]
    fn a_finished_file_starts_again_without_its_subtitle_shift() {
        let mut s = Settings::default();
        s.record_position("a.mkv", 600.0, 3600.0);
        s.record_subtitle_delay("a.mkv", -0.5);
        s.record_position("a.mkv", 3595.0, 3600.0);
        s.record_position("a.mkv", 600.0, 3600.0);
        assert_eq!(s.resume_for("a.mkv").map(|e| e.subtitle_delay), Some(0.0));
    }

    #[test]
    fn a_shift_of_zero_is_not_written_and_entries_without_one_still_load() {
        let mut s = Settings::default();
        s.record_position("a.mkv", 120.0, 3600.0);
        assert_eq!(s.to_json()["resume"][0], serde_json::json!({"path": "a.mkv", "seconds": 120.0}));
        s.record_subtitle_delay("a.mkv", -0.7);
        assert_eq!(s.to_json()["resume"][0]["subtitle_delay"], Value::from(-0.7));
        let old = Settings::from_json(&serde_json::json!({"resume": [{"path": "b.mkv", "seconds": 30.0}]})).expect("an object");
        assert_eq!(old.resume_for("b.mkv").map(|e| e.subtitle_delay), Some(0.0));
    }

    #[test]
    fn a_silly_speed_subtitle_size_or_shift_is_brought_back_into_range() {
        let json = serde_json::json!({"speed": 99, "subtitle_scale": -1, "resume": [{"path": "a", "seconds": 5.0, "subtitle_delay": 9000}]});
        let s = Settings::from_json(&json).expect("an object");
        assert_eq!((s.speed, s.subtitle_scale), (SPEED_MAX, SUBTITLE_SCALE_MIN));
        assert_eq!(s.resume_for("a").map(|e| e.subtitle_delay), Some(SUBTITLE_DELAY_MAX));
        let s = Settings::from_json(&serde_json::json!({"speed": "fast", "subtitle_scale": null})).expect("an object");
        assert_eq!((s.speed, s.subtitle_scale), (1.0, 1.0), "not a number at all: normal");
    }

    #[test]
    fn paths_compare_with_or_without_capitalisation() {
        assert!(same_path_with("C:\\Videos\\A.mkv", "c:\\videos\\a.MKV", true));
        assert!(!same_path_with("C:\\Videos\\A.mkv", "c:\\videos\\a.mkv", false));
        assert!(same_path_with("a.mkv", "a.mkv", false));
    }

    #[test]
    fn short_clips_can_be_resumed_too() {
        let mut s = Settings::default();
        // 40 s clip: 5 % is 2 s, so 20 s in is worth remembering (a fixed 10 s rule would not
        // matter here, but a 15 s clip would never have been resumable).
        assert!(s.record_position("clip.mp4", 8.0, 15.0));
        assert_eq!(s.resume_for("clip.mp4").map(|e| e.seconds), Some(8.0));
        assert!(s.record_position("clip.mp4", 0.5, 15.0), "the first second is forgotten");
    }

    #[test]
    fn unknown_length_or_nonsense_changes_nothing() {
        let mut s = Settings::default();
        assert!(!s.record_position("a.mkv", 120.0, 0.0));
        assert!(!s.record_position("a.mkv", f64::NAN, 3600.0));
        assert!(s.resume.is_empty());
    }

    #[test]
    fn the_most_recently_updated_file_comes_first_and_the_list_is_capped() {
        let mut s = Settings::default();
        for i in 0..(MAX_RESUME + 5) {
            s.record_position(&format!("f{i}"), 100.0, 3600.0);
        }
        assert_eq!(s.resume.len(), MAX_RESUME);
        assert_eq!(s.resume[0].path, format!("f{}", MAX_RESUME + 4));
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let dir = temp_dir("roundtrip");
        let file = dir.join("settings.json");
        let mut s = Settings { volume: 80.0, muted: true, speed: 1.5, subtitle_scale: 1.3, shuffle: true, repeat: Repeat::All, next_in_folder: false, ..Settings::default() };
        s.add_recent("C:\\Videos\\a b.mkv");
        s.record_position("C:\\Videos\\a b.mkv", 99.5, 1000.0);
        s.record_subtitle_delay("C:\\Videos\\a b.mkv", -0.7);
        save(&file, &s).expect("save works");
        let loaded = load(&file);
        assert_eq!(loaded.settings, s);
        assert!(loaded.saving_allowed && loaded.problem.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_is_normal() {
        let dir = temp_dir("missing");
        let loaded = load(&dir.join("nope.json"));
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.saving_allowed && loaded.problem.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_put_aside_never_overwritten() {
        let dir = temp_dir("damaged");
        for (i, bad) in [&b"{ this is not json"[..], b"{\"volume\": 80, \"recent\": [", b"[1, 2, 3]", b"\xff\xfe\x00 not utf8"].iter().enumerate() {
            let file = dir.join("settings.json");
            std::fs::write(&file, bad).expect("write");
            let loaded = load(&file);
            assert_eq!(loaded.settings, Settings::default(), "case {i}");
            assert!(loaded.saving_allowed, "case {i}: the file was moved away, so saving is safe");
            assert!(loaded.problem.is_some(), "case {i}");
            assert!(!file.exists(), "case {i}: the damaged file must be moved, not left to be overwritten");
            assert_eq!(std::fs::read(dir.join("settings.json.bad")).expect("kept"), *bad, "case {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_file_switches_saving_off() {
        let dir = temp_dir("unreadable");
        // A directory where the file should be: reading it fails with something other than "not found".
        std::fs::create_dir_all(dir.join("settings.json")).expect("make a directory in the way");
        let loaded = load(&dir.join("settings.json"));
        assert!(!loaded.saving_allowed);
        assert!(loaded.problem.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_file_or_a_byte_order_mark_is_fine() {
        let dir = temp_dir("bom");
        let file = write(&dir, b"");
        let loaded = load(&file);
        assert!(loaded.saving_allowed && loaded.problem.is_none());
        let file = write(&dir, b"\xef\xbb\xbf{\"volume\": 42.0}");
        let loaded = load(&file);
        assert_eq!(loaded.settings.volume, 42.0);
        assert!(loaded.problem.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_wrong_field_or_entry_costs_only_itself() {
        let dir = temp_dir("lenient");
        let file = write(
            &dir,
            br#"{"volume": "loud", "repeat": "sideways", "muted": true,
                 "recent": ["a.mkv", 7, "b.mkv"],
                 "resume": [{"path": "a.mkv"}, {"path": "b.mkv", "seconds": 30.0}, "junk"]}"#,
        );
        let loaded = load(&file);
        let s = loaded.settings;
        assert_eq!(s.volume, 100.0, "the bad volume falls back");
        assert_eq!(s.repeat, Repeat::Off);
        assert!(s.muted, "the good field is kept");
        assert_eq!(s.recent, vec!["a.mkv".to_owned(), "b.mkv".to_owned()]);
        assert_eq!(s.resume, vec![ResumeEntry { path: "b.mkv".into(), seconds: 30.0, subtitle_delay: 0.0, audio_delay: 0.0 }]);
        assert!(loaded.saving_allowed && loaded.problem.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_from_a_newer_version_survive_a_save() {
        let dir = temp_dir("newer");
        let file = write(&dir, br#"{"volume": 60.0, "layout": {"compact": true}, "brightness": 1.5}"#);
        let loaded = load(&file);
        save(&file, &loaded.settings).expect("save works");
        let text = std::fs::read_to_string(&file).expect("read back");
        let json: Value = serde_json::from_str(&text).expect("valid json");
        assert_eq!(json["layout"]["compact"], Value::Bool(true));
        assert_eq!(json["brightness"], Value::from(1.5));
        assert_eq!(json["volume"], Value::from(60.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn silly_values_are_repaired_and_oversize_lists_cut() {
        let dir = temp_dir("silly");
        let many: Vec<String> = (0..50).map(|i| format!("\"f{i}\"")).collect();
        let text = format!(r#"{{"volume": 9000, "resume": [{{"path": "a", "seconds": -5.0}}], "recent": [{}]}}"#, many.join(","));
        let file = write(&dir, text.as_bytes());
        let s = load(&file).settings;
        assert_eq!(s.volume, 150.0);
        assert!(s.resume.is_empty());
        assert_eq!(s.recent.len(), MAX_RECENT);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_theme_is_kept_and_a_path_is_never_taken_for_one() {
        let dir = temp_dir("theme");
        let file = dir.join("settings.json");
        let chosen = Settings { theme: "sunset.json".to_owned(), ..Settings::default() };
        save(&file, &chosen).expect("save works");
        assert_eq!(load(&file).settings.theme, "sunset.json");
        for bad in [r#""..\\..\\evil.json""#, r#""a/b.json""#, r#""C:themes.json""#, r#""""#, "7", r#""..""#] {
            let file = write(&dir, format!(r#"{{"theme": {bad}, "volume": 40}}"#).as_bytes());
            let loaded = load(&file).settings;
            assert_eq!(loaded.theme, DEFAULT_THEME, "{bad}");
            assert_eq!(loaded.volume, 40.0, "the rest of the file still counts");
        }
        assert!(is_theme_id("midnight") && is_theme_id("My theme (2).json") && !is_theme_id(&"x".repeat(81)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_saver_writes_the_newest_version_before_it_is_dropped() {
        let dir = temp_dir("saver");
        let file = dir.join("settings.json");
        let saver = Saver::start(file.clone());
        for volume in [10.0, 20.0, 30.0] {
            saver.save(&Settings { volume, ..Settings::default() });
        }
        drop(saver);
        assert_eq!(load(&file).settings.volume, 30.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_survives_a_save_and_load_and_a_bad_one_is_dropped() {
        let dir = temp_dir("window");
        let file = dir.join("settings.json");
        let window = WindowState { x: 120.0, y: 80.0, width: 1100.0, height: 650.0, scale: 1.25, maximized: true };
        save(&file, &Settings { window: Some(window.clone()), ..Settings::default() }).expect("save works");
        assert_eq!(load(&file).settings.window, Some(window));
        let file = write(&dir, br#"{"volume": 50, "window": {"x": 0, "y": 0, "width": 99999999, "height": 600}}"#);
        let loaded = load(&file);
        assert_eq!(loaded.settings.window, None, "a silly window is ignored, the rest is kept");
        assert_eq!(loaded.settings.volume, 50.0);
        let file = write(&dir, br#"{"window": {"x": 10, "y": 20, "width": 800, "height": 600}}"#);
        let w = load(&file).settings.window.expect("scale and maximized have defaults");
        assert_eq!((w.scale, w.maximized), (1.0, false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
