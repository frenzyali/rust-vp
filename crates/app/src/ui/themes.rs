//! Themes the user adds: small text files in the `themes` folder beside the settings file.
//!
//! A theme file is JSON with the fifteen colours of [`Colors`] by name, and a name to show:
//!
//! ```json
//! { "name": "Plum", "bg": "#0c0a10", "surface": "#17141d", "accent": "#b388ff", ... }
//! ```
//!
//! A file is only offered when every colour is there and text can be read on its backgrounds; one
//! that is not says why on the Theme page. The folder is read on a worker thread, and only when
//! the Theme page is opened. At the start, at most the one chosen file is read.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::Color32;

use super::theme::{BUILT_IN, Colors, KEYS};
use crate::settings::is_theme_id;

/// A theme file is a few hundred bytes; anything much larger is not one.
const MAX_FILE: u64 = 16 * 1024;
/// More files than this in the folder are not looked at.
const MAX_FILES: usize = 60;
/// How much of a folder is looked through for them (someone may point it at a very full one).
const MAX_ENTRIES: usize = 2000;

/// The example written into a new themes folder. It is a theme like any other.
const EXAMPLE_NAME: &str = "plum.json";
const EXAMPLE: &str = r##"{
  "name": "Plum",

  "bg": "#0c0a10",
  "surface": "#17141d",
  "surface-2": "#221e2b",
  "surface-3": "#322c3f",
  "line": "#2d2838",
  "rail": "#3f3850",

  "text": "#f4f2f7",
  "text-2": "#aaa4b6",
  "text-3": "#8d8799",

  "accent": "#b388ff",
  "accent-hover": "#c5a3ff",
  "on-accent": "#1c0b3a",

  "knob": "#ffffff",
  "danger": "#ff7a70",
  "mark": "#ffbf47"
}
"##;
const README_NAME: &str = "How to make a theme.txt";
const README: &str = "Themes for rust-vp

Every .json file in this folder is a theme. Pick one in rust-vp under
Controls (the sliders icon on the bar), Theme.

To make your own: copy plum.json, give the copy another file name, and change
the colours in it with any text editor. Open the Theme page again to see it.

A colour is written as #rrggbb. All fifteen are needed:

  bg            the bar and the welcome screen
  surface       menus, the playlist panel, windows
  surface-2     tiles and buttons
  surface-3     what the pointer is on, inside a menu
  line          thin lines and outlines
  rail          the empty part of a slider
  text          text and icons
  text-2        less important text
  text-3        small labels, things that are switched off
  accent        what is played, switched on or chosen; the main button
  accent-hover  the main button under the pointer
  on-accent     text on top of the accent
  knob          the handle of a slider
  danger        errors
  mark          the section that repeats

\"name\" is what the theme is called in the list.

Text must be easy to tell from what is behind it. A file whose colours are too
close to each other is not offered, and the Theme page says which two.

A theme only changes colours. Sizes, shapes and where things are stay the same.
";

/// One file of the themes folder.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeFile {
    /// The file name, which is also what the settings file keeps.
    pub id: String,
    /// The name to show.
    pub name: String,
    /// The colours, or why the file cannot be used (in words for the user).
    pub colors: Result<Colors, String>,
}

/// `#rrggbb` (the `#` may be left out).
fn parse_color(text: &str) -> Option<Color32> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some(super::theme::rgb(channel(0)?, channel(2)?, channel(4)?))
}

/// Reads the text of a theme file: the name it gives itself (if any) and its colours.
pub fn parse(text: &str) -> Result<(Option<String>, Colors), String> {
    let text = text.trim_start_matches('\u{feff}');
    let value: serde_json::Value = serde_json::from_str(text).map_err(|error| format!("it is not written the way a theme file is (line {})", error.line()))?;
    let object = value.as_object().ok_or_else(|| "it is not a list of colours in { }".to_owned())?;
    let mut colors = [Color32::TRANSPARENT; 15];
    for (slot, key) in colors.iter_mut().zip(KEYS) {
        let entry = object.get(key).ok_or_else(|| format!("\"{key}\" is missing"))?;
        *slot = entry.as_str().and_then(parse_color).ok_or_else(|| format!("\"{key}\" is not a colour like #4f8cff"))?;
    }
    let colors = Colors::from_array(colors);
    if let Some(problem) = colors.problem() {
        return Err(problem);
    }
    let name = object.get("name").and_then(serde_json::Value::as_str).map(str::trim).filter(|name| !name.is_empty());
    Ok((name.map(|name| name.chars().take(40).collect()), colors))
}

/// Reads one theme file. `id` is its file name.
fn read(folder: &Path, id: &str) -> ThemeFile {
    let stem = Path::new(id).file_stem().map_or_else(|| id.to_owned(), |stem| stem.to_string_lossy().into_owned());
    let path = folder.join(id);
    let text = match std::fs::metadata(&path) {
        Ok(found) if !found.is_file() => Err("it is not a file".to_owned()),
        Ok(found) if found.len() > MAX_FILE => Err("it is too large to be a theme file".to_owned()),
        Ok(_) => std::fs::read_to_string(&path).map_err(|_| "it could not be read".to_owned()),
        Err(_) => Err("the file is not in the themes folder any more".to_owned()),
    };
    match text.and_then(|text| parse(&text)) {
        Ok((name, colors)) => ThemeFile { id: id.to_owned(), name: name.unwrap_or(stem), colors: Ok(colors) },
        Err(why) => ThemeFile { id: id.to_owned(), name: stem, colors: Err(why) },
    }
}

/// Every `.json` file of the folder, by name. A folder that is not there has none.
fn read_folder(folder: &Path) -> Vec<ThemeFile> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut ids: Vec<String> = entries
        .take(MAX_ENTRIES)
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    // By name before any are left out: with too many files it is always the same ones that show.
    ids.sort_by_key(|id| id.to_lowercase());
    ids.truncate(MAX_FILES);
    ids.iter()
        .map(|id| {
            if is_theme_id(id) {
                return read(folder, id);
            }
            // The settings could not hold its name: say so, instead of leaving it out without a word.
            ThemeFile { id: id.clone(), name: id.clone(), colors: Err("its file name is too long, or has a sign in it that a name cannot have".to_owned()) }
        })
        .collect()
}

/// Makes the folder (with the example, the first time) and shows it in the file manager.
fn open_folder(folder: &Path) -> Result<(), String> {
    let cannot = |what: &str| format!("The themes folder could not be {what} ({}).", folder.display());
    if !folder.is_dir() {
        std::fs::create_dir_all(folder).map_err(|_| cannot("made"))?;
        // Only into a folder that was just made: an example the user deleted stays deleted.
        let _ = std::fs::write(folder.join(EXAMPLE_NAME), EXAMPLE);
        let _ = std::fs::write(folder.join(README_NAME), README);
    }
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(folder).spawn().map(drop).map_err(|_| cannot("opened"))
}

/// What a worker thread sends back.
enum Answer {
    Found(Vec<ThemeFile>),
    /// The folder could not be made or opened.
    Problem(String),
}

/// The themes folder and what was last found in it.
pub struct Themes {
    /// `None` when there is no place for settings at all.
    folder: Option<PathBuf>,
    /// The files, as of the last time the Theme page was opened.
    pub found: Vec<ThemeFile>,
    answers: Option<Receiver<Answer>>,
}

impl Themes {
    /// `config` is the settings file; the themes live in a folder beside it.
    pub fn new(config: Option<&Path>) -> Self {
        Self { folder: config.and_then(Path::parent).map(|dir| dir.join("themes")), found: Vec::new(), answers: None }
    }

    pub fn has_folder(&self) -> bool {
        self.folder.is_some()
    }

    /// The name and colours of theme `id`. For a file of the user's this reads that one small file,
    /// so it is for the start of the app only; afterwards [`Themes::found`] has them.
    pub fn load(&self, id: &str) -> Result<(String, Colors), String> {
        if let Some((_, name, colors)) = BUILT_IN.iter().find(|(built_in, ..)| *built_in == id) {
            return Ok(((*name).to_owned(), *colors));
        }
        let folder = self.folder.as_deref().filter(|_| is_theme_id(id)).ok_or_else(|| "there is no themes folder".to_owned())?;
        let file = read(folder, id);
        file.colors.map(|colors| (file.name, colors))
    }

    /// The name and colours of theme `id` from what is already known, without touching the disk.
    pub fn known(&self, id: &str) -> Option<(String, Colors)> {
        if let Some((_, name, colors)) = BUILT_IN.iter().find(|(built_in, ..)| *built_in == id) {
            return Some(((*name).to_owned(), *colors));
        }
        let file = self.found.iter().find(|file| file.id == id)?;
        file.colors.as_ref().ok().map(|colors| (file.name.clone(), *colors))
    }

    fn work(&mut self, ctx: &egui::Context, job: impl FnOnce(&Path) -> Answer + Send + 'static) {
        let Some(folder) = self.folder.clone() else { return };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // The receiver is gone when the app is closing; nothing to do then.
            let _ = tx.send(job(&folder));
            ctx.request_repaint();
        });
        self.answers = Some(rx);
    }

    /// Reads the folder again (on a worker thread: it may be on a slow drive).
    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.work(ctx, |folder| Answer::Found(read_folder(folder)));
    }

    /// Shows the folder in the file manager, then reads it (the example may just have been written).
    pub fn open_folder(&mut self, ctx: &egui::Context) {
        self.work(ctx, |folder| match open_folder(folder) {
            Ok(()) => Answer::Found(read_folder(folder)),
            Err(problem) => Answer::Problem(problem),
        });
    }

    /// Picks up what a worker found. Returns a problem to tell the user about, if there is one.
    pub fn poll(&mut self) -> Option<String> {
        let answer = match self.answers.as_ref()?.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        self.answers = None;
        match answer? {
            Answer::Found(found) => {
                self.found = found;
                None
            }
            Answer::Problem(problem) => Some(problem),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::MIDNIGHT;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-vp-themes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder");
        dir
    }

    /// Midnight, written the way a theme file is.
    fn midnight_file() -> serde_json::Map<String, serde_json::Value> {
        let mut object = serde_json::Map::new();
        for (key, color) in KEYS.iter().zip(MIDNIGHT.to_array()) {
            object.insert((*key).to_owned(), format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b()).into());
        }
        object
    }

    #[test]
    fn the_example_is_a_theme_that_can_be_used() {
        let (name, colors) = parse(EXAMPLE).expect("the example reads");
        assert_eq!(name.as_deref(), Some("Plum"));
        assert_eq!(colors.problem(), None);
        for key in KEYS {
            assert!(README.contains(key), "the instructions name \"{key}\"");
        }
    }

    #[test]
    fn a_theme_file_round_trips() {
        let mut object = midnight_file();
        object.insert("name".into(), "  My night  ".into());
        object.insert("something-from-later".into(), 5.into());
        let text = format!("\u{feff}{}", serde_json::Value::Object(object));
        assert_eq!(parse(&text), Ok((Some("My night".to_owned()), MIDNIGHT)));
    }

    #[test]
    fn a_file_that_cannot_be_used_says_why_in_plain_words() {
        let mut missing = midnight_file();
        missing.remove("accent");
        assert_eq!(parse(&serde_json::Value::Object(missing).to_string()), Err("\"accent\" is missing".to_owned()));

        let mut wrong = midnight_file();
        wrong.insert("line".into(), "blue".into());
        assert_eq!(parse(&serde_json::Value::Object(wrong).to_string()), Err("\"line\" is not a colour like #4f8cff".to_owned()));

        let mut grey = midnight_file();
        grey.insert("text".into(), "#16171a".into());
        let why = parse(&serde_json::Value::Object(grey).to_string()).expect_err("text nobody can read");
        assert_eq!(why, "\"text\" is too hard to tell from \"bg\"");

        assert!(parse("not json").expect_err("not a theme").contains("line 1"));
        assert_eq!(parse("[1, 2]"), Err("it is not a list of colours in { }".to_owned()));
        assert_eq!(parse_color("4F8CFF"), parse_color("#4f8cff"));
        assert_eq!(parse_color("#4f8cf"), None);
        assert_eq!(parse_color("#4f8cfg"), None);
    }

    #[test]
    fn the_folder_lists_its_json_files_and_nothing_else() {
        let dir = temp_dir("list");
        std::fs::write(dir.join("b-broken.json"), "{").expect("written");
        std::fs::write(dir.join("A-plum.JSON"), EXAMPLE).expect("written");
        std::fs::write(dir.join("notes.txt"), EXAMPLE).expect("written");
        std::fs::write(dir.join("huge.json"), " ".repeat(MAX_FILE as usize + 1)).expect("written");
        std::fs::create_dir(dir.join("c-folder.json")).expect("a folder");
        let long = format!("{}.json", "z".repeat(90));
        std::fs::write(dir.join(&long), EXAMPLE).expect("written");
        let found = read_folder(&dir);
        let ids: Vec<&str> = found.iter().map(|file| file.id.as_str()).collect();
        assert_eq!(ids, ["A-plum.JSON", "b-broken.json", "c-folder.json", "huge.json", long.as_str()]);
        assert_eq!(found[0].name, "Plum");
        assert!(found[0].colors.is_ok());
        assert_eq!(found[1].name, "b-broken", "a broken file is called by its file name");
        assert!(found[1].colors.is_err());
        assert_eq!(found[2].colors, Err("it is not a file".to_owned()));
        assert_eq!(found[3].colors, Err("it is too large to be a theme file".to_owned()));
        assert!(found[4].colors.is_err(), "a name the settings cannot hold is listed, not left out without a word");
        assert!(read_folder(&dir.join("nowhere")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_chosen_theme_is_found_by_its_name_and_a_path_never_is() {
        let dir = temp_dir("load");
        let themes_dir = dir.join("themes");
        std::fs::create_dir_all(&themes_dir).expect("a folder");
        std::fs::write(themes_dir.join("plum.json"), EXAMPLE).expect("written");
        std::fs::write(dir.join("outside.json"), EXAMPLE).expect("written");
        let mut themes = Themes::new(Some(&dir.join("settings.json")));
        assert!(themes.has_folder());
        assert_eq!(themes.load("paper").map(|(name, _)| name), Ok("Paper".to_owned()));
        assert_eq!(themes.load("plum.json").map(|(name, _)| name), Ok("Plum".to_owned()));
        assert!(themes.load("../outside.json").is_err(), "only files of the themes folder");
        assert!(themes.load("gone.json").is_err());
        assert_eq!(themes.known("plum.json"), None, "not read yet");
        themes.found = read_folder(&themes_dir);
        assert_eq!(themes.known("plum.json").map(|(name, _)| name), Some("Plum".to_owned()));
        assert_eq!(themes.known("forest").map(|(name, _)| name), Some("Forest".to_owned()));
        assert!(Themes::new(None).load("plum.json").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
