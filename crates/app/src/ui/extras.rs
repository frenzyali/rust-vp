//! Controls for clear voices, sound delay, chapters, picture shape and zoom, saved pictures and
//! the section to repeat (issue 107). The player does the work; this turns buttons and keys into calls.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rust_vp_player::{Chapter, LOOP_MIN, PlaybackState};

use super::App;
use super::actions::{Action, delay_label, step_tenths};
use super::controls::format_time;

/// Picture shapes offered in the menu.
const SHAPES: &[(&str, f64)] = &[("16:9", 16.0 / 9.0), ("4:3", 4.0 / 3.0), ("2.35:1", 2.35)];
/// Zoom steps, for black bars that are part of the film itself.
const ZOOMS: &[f64] = &[1.0, 1.15, 1.33, 1.5];
/// How long a short message stays over the picture.
const MESSAGE_TIME: Duration = Duration::from_secs(4);
/// "Previous chapter" goes to the start of this one when it is further in than this.
const CHAPTER_RESTARTS_AFTER: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extra {
    ToggleClearVoices,
    /// Play the sound later (positive) or earlier (negative) by this many seconds.
    AudioDelayBy(f64),
    AudioDelayReset,
    ToggleFill,
    SetZoom(f64),
    StepZoom,
    SetShape(Option<f64>),
    /// Normal, fill, 16:9, 4:3, 2.35:1 and round again.
    StepShape,
    SavePicture,
    /// The B key: set the start, then the end, then clear.
    StepSection,
    SectionStart,
    SectionEnd,
    SectionClear,
    NextChapter,
    PreviousChapter,
}

/// What is kept between frames.
#[derive(Default)]
pub struct Extras {
    /// Start of a section whose end is not set yet (the player only takes a whole one).
    pub section_start: Option<f64>,
    /// Names of the pictures saved since the start.
    pictures: Vec<PathBuf>,
    /// A short message over the picture, and when it appeared.
    message: Option<(String, Instant)>,
}

impl Extras {
    pub fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
    }

    pub fn quiet(&mut self) {
        self.message = None;
    }

    /// Draws the message over the video (an `Area`, so that the video window does not hide it).
    pub fn show_message(&mut self, ctx: &egui::Context) {
        let Some((text, since)) = &self.message else { return };
        let Some(left) = MESSAGE_TIME.checked_sub(since.elapsed()) else {
            self.message = None;
            return;
        };
        egui::Area::new(egui::Id::NULL.with("short_message"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 40.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.add(egui::Label::new(text).extend()));
            });
        ctx.request_repaint_after(left);
    }
}

/// The chapter playing at `seconds`: its number from 0. A jump to a start can land one frame before it.
pub fn chapter_at(chapters: &[Chapter], seconds: f64) -> Option<usize> {
    chapters.iter().rposition(|c| c.start <= seconds + 0.1)
}

pub fn chapter_name(chapters: &[Chapter], index: usize) -> String {
    let title = chapters.get(index).and_then(|c| c.title.as_deref());
    title.map_or_else(|| format!("Chapter {}", index + 1), |t| t.chars().take(60).collect())
}

/// Where "next chapter" goes; `None` in the last one.
fn next_chapter(chapters: &[Chapter], position: f64) -> Option<usize> {
    chapters.iter().position(|c| c.start > position + 0.5)
}

/// Where "previous chapter" goes: the start of this one, or the one before when just started.
fn previous_chapter(chapters: &[Chapter], position: f64) -> Option<usize> {
    let current = chapter_at(chapters, position)?;
    let restart = position - chapters[current].start > CHAPTER_RESTARTS_AFTER;
    Some(if restart { current } else { current.saturating_sub(1) })
}

/// The next of the fill / shape choices after the present one, and its name.
fn next_shape(fill: bool, aspect: Option<f64>) -> (bool, Option<f64>, &'static str) {
    if fill {
        return (false, Some(SHAPES[0].1), SHAPES[0].0);
    }
    let Some(now) = aspect else { return (true, None, "Fill the screen: edges cut off (A for the next shape)") };
    let index = SHAPES.iter().position(|(_, r)| (r - now).abs() < 0.001);
    match index.and_then(|i| SHAPES.get(i + 1)) {
        Some(&(name, ratio)) => (false, Some(ratio), name),
        None => (false, None, "Normal picture"),
    }
}

/// Whether the next files are filled too, after the A key. The key is easily pressed by accident, so
/// it can switch the remembered choice off but not on; only the menu does that.
fn fill_after_key(remembered: bool, fill: bool) -> bool {
    remembered && fill
}

fn next_zoom(zoom: f64) -> f64 {
    ZOOMS.iter().copied().find(|&z| z > zoom + 0.001).unwrap_or(ZOOMS[0])
}

/// Where saved pictures go: `rust-vp` in the user's Pictures folder.
fn pictures_folder() -> Option<PathBuf> {
    Some(user_pictures()?.join("rust-vp"))
}

/// Windows is asked, because the folder is often moved (OneDrive's backup does).
#[cfg(windows)]
fn user_pictures() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: a valid folder id, and no token (the current user).
    let text = unsafe { SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: on success Windows returns a NUL-terminated string, which stays ours until freed below.
    let path = std::ffi::OsString::from_wide(unsafe { text.as_wide() });
    // SAFETY: the string is ours to free, once, with this function; it is not used afterwards.
    unsafe { CoTaskMemFree(Some(text.as_ptr().cast_const().cast())) };
    Some(PathBuf::from(path))
}

#[cfg(not(windows))]
fn user_pictures() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).map(|home| home.join("Pictures"))
}

/// A name that is not taken: the player replaces a file that is already there. `given` are the names
/// handed out before, whose files may not be written yet.
fn free_picture_name(folder: &Path, video: &Path, position: f64, given: &[PathBuf]) -> PathBuf {
    let stem: String = video.file_stem().map_or_else(|| "picture".into(), |s| s.to_string_lossy().into_owned()).chars().take(80).collect();
    let stem = format!("{stem} {}", format_time(position).replace(':', "-"));
    let mut path = folder.join(format!("{stem}.png"));
    let mut number = 2;
    while path.exists() || given.contains(&path) {
        path = folder.join(format!("{stem} ({number}).png"));
        number += 1;
    }
    path
}

impl App {
    /// Remembers whether files are opened with the picture filling the screen.
    fn keep_fill(&mut self, fill: bool) {
        if self.settings.fill != fill {
            self.settings.fill = fill;
            self.persist();
        }
    }

    pub(super) fn apply_extra(&mut self, extra: Extra) {
        let Ok(player) = &mut self.player else { return };
        let st = player.state();
        let loaded = st.file.is_some();
        match extra {
            // These two work with nothing open and are remembered.
            Extra::ToggleClearVoices => {
                player.set_clear_voices(!st.clear_voices);
                self.extras.say(if st.clear_voices { "Clear voices off" } else { "Clear voices on" });
            }
            Extra::ToggleFill => {
                player.set_fill(!st.fill);
                self.keep_fill(!st.fill);
            }
            _ if !loaded => {}
            Extra::AudioDelayBy(delta) => player.set_audio_delay(step_tenths(st.audio_delay, delta)),
            Extra::AudioDelayReset => player.set_audio_delay(0.0),
            Extra::SetZoom(zoom) => player.set_zoom(zoom),
            Extra::StepZoom => {
                let zoom = next_zoom(st.zoom);
                player.set_zoom(zoom);
                self.extras.say(format!("Zoom {:.0}%", zoom * 100.0));
            }
            Extra::SetShape(aspect) => {
                player.set_fill(false);
                player.set_aspect(aspect);
                self.keep_fill(false);
            }
            Extra::StepShape => {
                let (fill, aspect, name) = next_shape(st.fill, st.aspect);
                player.set_fill(fill);
                player.set_aspect(aspect);
                self.extras.say(name);
                self.keep_fill(fill_after_key(self.settings.fill, fill));
            }
            Extra::SavePicture => {
                let Some(video) = st.file.filter(|_| st.video_size.is_some()) else { return };
                let Some(folder) = pictures_folder() else {
                    self.notice = Some("The picture could not be saved: no Pictures folder was found.".to_owned());
                    return;
                };
                if let Err(error) = std::fs::create_dir_all(&folder) {
                    self.notice = Some(format!("The picture could not be saved: {} cannot be made ({error}).", folder.display()));
                    return;
                }
                let path = free_picture_name(&folder, &video, st.position, &self.extras.pictures);
                match player.save_picture(&path) {
                    Ok(()) => self.extras.pictures.push(path),
                    Err(error) => self.notice = Some(error.to_string()),
                }
            }
            Extra::StepSection => {
                let next = if st.loop_range.is_some() {
                    Extra::SectionClear
                } else if self.extras.section_start.is_some() {
                    Extra::SectionEnd
                } else {
                    Extra::SectionStart
                };
                self.apply_extra(next);
            }
            Extra::SectionStart => {
                player.set_loop(None);
                self.extras.section_start = Some(st.position);
                self.extras.say(format!("Repeat from {} (press B again at the end)", format_time(st.position)));
            }
            Extra::SectionEnd => {
                let Some(start) = self.extras.section_start else { return };
                if st.position - start < LOOP_MIN {
                    self.extras.say("The end must be after the start");
                    return;
                }
                player.set_loop(Some((start, st.position)));
                // The player does not jump back by itself from the end.
                player.seek_to(start);
                self.extras.section_start = None;
                self.extras.say(format!("Repeating {} to {}", format_time(start), format_time(st.position)));
            }
            Extra::SectionClear => {
                player.set_loop(None);
                self.extras.section_start = None;
                self.extras.say("Repeat off");
            }
            Extra::NextChapter | Extra::PreviousChapter => {
                let chapters = player.chapters();
                let target = if extra == Extra::NextChapter {
                    next_chapter(chapters, st.position)
                } else {
                    previous_chapter(chapters, st.position)
                };
                if let Some(index) = target {
                    let (start, name) = (chapters[index].start, chapter_name(chapters, index));
                    player.seek_to(start);
                    self.extras.say(name);
                }
            }
        }
    }
}

fn button(ui: &mut egui::Ui, label: &str, extra: Extra, actions: &mut Vec<Action>) {
    if ui.button(label).clicked() {
        actions.push(Action::Extra(extra));
    }
}

/// The lower part of the Audio menu.
pub fn audio_rows(ui: &mut egui::Ui, st: &PlaybackState, actions: &mut Vec<Action>) {
    ui.separator();
    let mut clear = st.clear_voices;
    if ui.checkbox(&mut clear, "Clear voices").on_hover_text("Quiet speech louder, loud scenes softer").changed() {
        actions.push(Action::Extra(Extra::ToggleClearVoices));
    }
    ui.horizontal(|ui| {
        ui.label(format!("Delay {}", delay_label(st.audio_delay)));
        for (label, step) in [("-1 s", -1.0), ("-0.1", -0.1), ("+0.1", 0.1), ("+1 s", 1.0)] {
            button(ui, label, Extra::AudioDelayBy(step), actions);
        }
        button(ui, "Reset", Extra::AudioDelayReset, actions);
    });
}

/// The Picture menu.
pub fn picture_menu(ui: &mut egui::Ui, st: &PlaybackState, actions: &mut Vec<Action>) {
    let mut fill = st.fill;
    if ui.checkbox(&mut fill, "Fill the screen, cutting off the edges (A steps through)").changed() {
        actions.push(Action::Extra(Extra::ToggleFill));
    }
    ui.horizontal(|ui| {
        ui.label("Shape");
        if ui.selectable_label(st.aspect.is_none(), "As in file").clicked() {
            actions.push(Action::Extra(Extra::SetShape(None)));
        }
        for &(name, ratio) in SHAPES {
            if ui.selectable_label(st.aspect.is_some_and(|a| (a - ratio).abs() < 0.001), name).clicked() {
                actions.push(Action::Extra(Extra::SetShape(Some(ratio))));
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Zoom (Z)").on_hover_text("For black bars that are part of the film");
        for &zoom in ZOOMS {
            if ui.selectable_label((st.zoom - zoom).abs() < 0.001, format!("{:.0}%", zoom * 100.0)).clicked() {
                actions.push(Action::Extra(Extra::SetZoom(zoom)));
            }
        }
    });
    ui.separator();
    if ui.add_enabled(st.video_size.is_some(), egui::Button::new("Save picture (C)")).clicked() {
        actions.push(Action::Extra(Extra::SavePicture));
        ui.close();
    }
}

/// The "Repeat section" menu.
pub fn section_menu(ui: &mut egui::Ui, st: &PlaybackState, start: Option<f64>, actions: &mut Vec<Action>) {
    if let Some((a, b)) = st.loop_range {
        ui.label(format!("{} to {}", format_time(a), format_time(b)));
    } else if let Some(a) = start {
        ui.label(format!("From {}", format_time(a)));
    }
    button(ui, "Start here", Extra::SectionStart, actions);
    if ui.add_enabled(start.is_some(), egui::Button::new("End here")).clicked() {
        actions.push(Action::Extra(Extra::SectionEnd));
    }
    if ui.add_enabled(start.is_some() || st.loop_range.is_some(), egui::Button::new("Clear")).clicked() {
        actions.push(Action::Extra(Extra::SectionClear));
    }
    ui.weak("Key: B");
}

/// The Chapters menu.
pub fn chapter_menu(ui: &mut egui::Ui, chapters: &[Chapter], position: f64, actions: &mut Vec<Action>) {
    let current = chapter_at(chapters, position);
    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        for (index, chapter) in chapters.iter().enumerate() {
            let text = format!("{}  {}", format_time(chapter.start), chapter_name(chapters, index));
            if ui.selectable_label(current == Some(index), text).clicked() {
                actions.push(Action::SeekTo(chapter.start));
                ui.close();
            }
        }
    });
    ui.weak("Keys: Page Up, Page Down");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters() -> Vec<Chapter> {
        [0.0, 60.0, 120.0].into_iter().map(|start| Chapter { title: None, start }).collect()
    }

    #[test]
    fn chapter_steps() {
        let c = chapters();
        assert_eq!(next_chapter(&c, 0.0), Some(1));
        assert_eq!(next_chapter(&c, 59.8), Some(2), "as good as in the second one");
        assert_eq!(next_chapter(&c, 130.0), None);
        assert_eq!(previous_chapter(&c, 100.0), Some(1), "back to the start of this one");
        assert_eq!(previous_chapter(&c, 61.0), Some(0));
        assert_eq!(previous_chapter(&c, 1.0), Some(0));
        assert_eq!(previous_chapter(&[], 1.0), None);
        assert_eq!(chapter_name(&c, 1), "Chapter 2");
    }

    #[test]
    fn the_shape_key_goes_round() {
        let (mut fill, mut aspect) = (false, None);
        let mut seen = Vec::new();
        for _ in 0..5 {
            let next = next_shape(fill, aspect);
            (fill, aspect) = (next.0, next.1);
            seen.push(next.2);
        }
        assert!(seen[0].starts_with("Fill the screen"));
        assert_eq!(seen[1..], ["16:9", "4:3", "2.35:1", "Normal picture"]);
        assert_eq!(next_zoom(1.0), 1.15);
        assert_eq!(next_zoom(1.5), 1.0);
    }

    #[test]
    fn the_shape_key_never_makes_later_files_fill() {
        assert!(!fill_after_key(false, true), "one press by accident is for this file only");
        assert!(!fill_after_key(true, false), "but it can switch a remembered fill off");
    }

    #[test]
    fn a_saved_picture_never_replaces_one() {
        let folder = std::env::temp_dir().join(format!("rust-vp-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let first = free_picture_name(&folder, Path::new("My Film.mkv"), 65.0, &[]);
        assert_eq!(first, folder.join("My Film 1-05.png"));
        std::fs::write(&first, b"x").expect("written");
        assert_eq!(free_picture_name(&folder, Path::new("My Film.mkv"), 65.0, &[]), folder.join("My Film 1-05 (2).png"));
        let second = [folder.join("My Film 1-05 (2).png")];
        assert_eq!(free_picture_name(&folder, Path::new("My Film.mkv"), 65.0, &second), folder.join("My Film 1-05 (3).png"), "not written yet");
        std::fs::remove_dir_all(&folder).expect("tidy up");
    }
}
