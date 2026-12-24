//! Bottom controls bar. Text labels on purpose: egui's built-in fonts lack the media glyphs
//! (they show as boxes). It shows the player's real state and returns what the user asked for.
use eframe::egui;
use rust_vp_player::{Chapter, PlaybackState};

use super::extras;
use super::sleep::{Sleep, SleepChoice};
use super::actions::{Action, SPEEDS, SUBTITLE_DELAY_STEP, SUBTITLE_SCALE_STEP, delay_label, seek_commit, speed_label, track_label};
use rust_vp_player::Track;
use crate::playlist::Repeat;

/// `m:ss`, or `h:mm:ss` from one hour up. Unknown/negative/NaN counts as zero.
pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 { seconds as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// What the controls bar remembers between frames.
#[derive(Default)]
pub struct ControlsState {
    /// Position (0..=1) shown while the user drags the seek bar; the real seek is sent on release.
    pub seek_preview: Option<f32>,
    /// Set every frame by `show` while the pointer is over (or dragging on) the seek bar.
    pub hover: Option<SeekHover>,
    /// Moments marked on the seek bar, set by the app every frame: chapter starts, and the
    /// ends of the section to repeat.
    pub chapter_marks: Vec<f64>,
    pub section_marks: Vec<f64>,
}

/// Where the pointer is on the seek bar, for the picture preview above it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeekHover {
    /// The moment under the pointer.
    pub seconds: f64,
    /// Where to centre the preview horizontally, and the top edge of the bar (screen points).
    pub x: f32,
    pub bar_top: f32,
}

/// The moment under the pointer at `x` on a bar spanning `left..right` (clamped to the video).
pub fn seconds_at(x: f32, left: f32, right: f32, duration: f64) -> f64 {
    if !x.is_finite() || right.partial_cmp(&left) != Some(std::cmp::Ordering::Greater) || duration.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return 0.0;
    }
    f64::from(((x - left) / (right - left)).clamp(0.0, 1.0)) * duration
}

/// What the controls need to know about the playlist.
pub struct PlaylistInfo<'a> {
    pub has_items: bool,
    /// Recently opened files, newest first.
    pub recent: &'a [String],
    /// "Automatic" was chosen for the audio (so it can be marked in the menu).
    pub audio_auto: bool,
    pub audio: &'a [Track],
    pub subtitles: &'a [Track],
    /// The hardware decoder in use (e.g. "d3d11va"); `None` = software decoding or nothing playing.
    pub hardware: Option<&'a str>,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub next_in_folder: bool,
    pub sleep: Sleep,
    pub panel_open: bool,
    /// "Tell me when a new version is out" is on.
    pub update_check: bool,
    pub chapters: &'a [Chapter],
    /// Start of a section whose end is not set yet.
    pub section_start: Option<f64>,
}

/// The seek bar with the two times.
fn seek_row(ui: &mut egui::Ui, st: &PlaybackState, ctl: &mut ControlsState, actions: &mut Vec<Action>) {
    // duration == 0.0 means "unknown / nothing loaded" (player contract).
    let can_seek = st.file.is_some() && st.duration > 0.0;
    ctl.hover = None;
    let live = if st.duration > 0.0 { (st.position / st.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let mut fraction = ctl.seek_preview.unwrap_or(live);

    ui.spacing_mut().slider_width = ui.available_width() - 110.0;
    ui.horizontal(|ui| {
        ui.label(format_time(f64::from(fraction) * st.duration));
        let seek = ui.add_enabled(can_seek, egui::Slider::new(&mut fraction, 0.0..=1.0).show_value(false));
        if st.duration > 0.0 {
            // The handle's centre travels between these, not between the edges of the widget.
            let inset = seek.rect.height() / 2.5;
            let (left, width) = (seek.rect.left() + inset, seek.rect.width() - 2.0 * inset);
            let marks = ctl.chapter_marks.iter().map(|&t| (t, ui.visuals().text_color(), 4.0));
            let marks = marks.chain(ctl.section_marks.iter().map(|&t| (t, egui::Color32::from_rgb(255, 190, 60), 8.0)));
            for (time, color, half) in marks {
                if time > 0.0 && time <= st.duration {
                    let x = left + width * (time / st.duration) as f32;
                    ui.painter().vline(x, seek.rect.center().y - half..=seek.rect.center().y + half, egui::Stroke::new(2.0, color));
                }
            }
        }
        if seek.changed() {
            ctl.seek_preview = Some(fraction);
        }
        if can_seek
            && (seek.hovered() || seek.dragged())
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            ctl.hover = Some(SeekHover {
                seconds: seconds_at(pos.x, seek.rect.left(), seek.rect.right(), st.duration),
                x: pos.x,
                bar_top: seek.rect.top(),
            });
        }
        if can_seek {
            let (preview, to_send) = seek_commit(ctl.seek_preview, seek.is_pointer_button_down_on(), st.duration);
            ctl.seek_preview = preview;
            actions.extend(to_send.map(Action::SeekTo));
        } else {
            // Stopped or a new file mid-drag: drop the preview instead of seeking to 0.
            ctl.seek_preview = None;
        }
        // The arrow keys are shortcuts, so a slider must not keep keyboard focus after the mouse is
        // released (one key press would otherwise move the slider AND fire the shortcut).
        if seek.has_focus() && !seek.is_pointer_button_down_on() {
            seek.surrender_focus();
        }
        ui.label(format_time(st.duration));
    });
}

/// The few controls that fit over the mini player.
pub fn show_mini(ui: &mut egui::Ui, state: Option<&PlaybackState>, ctl: &mut ControlsState) -> Vec<Action> {
    let mut actions = Vec::new();
    let default = PlaybackState::default();
    let st = state.unwrap_or(&default);
    let loaded = st.file.is_some();
    let mut volume = st.volume as f32;

    seek_row(ui, st, ctl, &mut actions);
    ui.horizontal(|ui| {
        if ui.add_enabled(loaded, egui::Button::new(if st.paused { "Play" } else { "Pause" })).clicked() {
            actions.push(Action::TogglePause);
        }
        if ui.add_enabled(state.is_some(), egui::Button::new(if st.muted { "Unmute" } else { "Mute" })).clicked() {
            actions.push(Action::ToggleMute);
        }
        ui.spacing_mut().slider_width = 80.0;
        let vol = ui.add_enabled(state.is_some(), egui::Slider::new(&mut volume, 0.0..=150.0).show_value(false));
        if vol.changed() {
            actions.push(Action::SetVolume(f64::from(volume)));
        }
        if vol.has_focus() && !vol.is_pointer_button_down_on() {
            vol.surrender_focus();
        }
        if ui.button("Full size").on_hover_text("Leave the mini player (T)").clicked() {
            actions.push(Action::ToggleMini);
        }
    });
    actions
}

pub fn show(ui: &mut egui::Ui, state: Option<&PlaybackState>, ctl: &mut ControlsState, list: &PlaylistInfo<'_>) -> Vec<Action> {
    let mut actions = Vec::new();
    let default = PlaybackState::default();
    let st = state.unwrap_or(&default);
    let has_player = state.is_some();
    let loaded = st.file.is_some();
    let mut volume = st.volume as f32;

    ui.add_space(6.0);
    seek_row(ui, st, ctl, &mut actions);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(has_player, egui::Button::new("Open")).clicked() {
            actions.push(Action::OpenDialog);
        }
        ui.add_enabled_ui(has_player && !list.recent.is_empty(), |ui| {
            ui.menu_button("Recent", |ui| {
                for name in list.recent {
                    let shown = std::path::Path::new(name).file_name().map_or_else(|| name.clone(), |n| n.to_string_lossy().into_owned());
                    if ui.button(shown).on_hover_text(name).clicked() {
                        actions.push(Action::OpenFiles(vec![std::path::PathBuf::from(name)]));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Clear history").on_hover_text("Forget recent files and where each file was left off").clicked() {
                    actions.push(Action::ClearHistory);
                    ui.close();
                }
            });
        });
        if ui.add_enabled(has_player && list.has_items, egui::Button::new("Prev")).clicked() {
            actions.push(Action::Prev);
        }
        if ui.add_enabled(loaded, egui::Button::new(if st.paused { "Play" } else { "Pause" })).clicked() {
            actions.push(Action::TogglePause);
        }
        if ui.add_enabled(loaded, egui::Button::new("Stop")).clicked() {
            actions.push(Action::Stop);
        }
        if ui.add_enabled(has_player && list.has_items, egui::Button::new("Next")).clicked() {
            actions.push(Action::Next);
        }
        ui.add_space(12.0);
        if ui.add_enabled(has_player, egui::Button::new(if st.muted { "Unmute" } else { "Mute" })).clicked() {
            actions.push(Action::ToggleMute);
        }
        ui.spacing_mut().slider_width = 110.0;
        let vol = ui.add_enabled(has_player, egui::Slider::new(&mut volume, 0.0..=150.0).show_value(false));
        if vol.changed() {
            actions.push(Action::SetVolume(f64::from(volume)));
        }
        if vol.has_focus() && !vol.is_pointer_button_down_on() {
            vol.surrender_focus();
        }
        ui.label(format!("{:.0}%", st.volume));
        ui.add_enabled_ui(has_player, |ui| {
            ui.menu_button(format!("Speed {}", speed_label(st.speed)), |ui| {
                for &speed in SPEEDS {
                    let current = (st.speed - speed).abs() < 1e-6;
                    if ui.selectable_label(current, speed_label(speed)).clicked() {
                        actions.push(Action::SetSpeed(speed));
                        ui.close();
                    }
                }
            });
        });
        ui.add_enabled_ui(loaded, |ui| {
            // Closes only when clicking outside: the Delay, Size and picture buttons can be pressed
            // repeatedly. The entries that must close a menu call `ui.close()` themselves.
            let keep_open = || egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            egui::containers::menu::MenuButton::new("Audio").config(keep_open()).ui(ui, |ui| {
                if ui.selectable_label(list.audio_auto, "Automatic").clicked() {
                    actions.push(Action::SelectAudio(None));
                    ui.close();
                }
                for track in list.audio {
                    if ui.selectable_label(track.selected, track_label(track)).clicked() {
                        actions.push(Action::SelectAudio(Some(track.id)));
                        ui.close();
                    }
                }
                extras::audio_rows(ui, st, &mut actions);
            });
            egui::containers::menu::MenuButton::new("Subtitles").config(keep_open()).ui(ui, |ui| {
                if ui.selectable_label(!list.subtitles.iter().any(|t| t.selected), "Off").clicked() {
                    actions.push(Action::SelectSubtitle(None));
                    ui.close();
                }
                for track in list.subtitles {
                    if ui.selectable_label(track.selected, track_label(track)).clicked() {
                        actions.push(Action::SelectSubtitle(Some(track.id)));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Load subtitle file...").clicked() {
                    actions.push(Action::SubtitleDialog);
                    ui.close();
                }
                if state.is_some_and(|s| s.file.is_some())
                    && ui.button("Find subtitles online...").clicked()
                {
                    actions.push(Action::OnlineFind);
                    ui.close();
                }
                if ui.button("SubDL key...").clicked() {
                    actions.push(Action::OnlineKey);
                    ui.close();
                }
                if let Some(state) = state {
                    // These stay open, so that a few clicks in a row are possible.
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(format!("Delay {}", delay_label(state.subtitle_delay)));
                        // Earlier (minus) on the left, later (plus) on the right; big steps for subtitles
                        // that are seconds off, small ones for the last touch.
                        for (label, step) in [("-5 s", -5.0), ("-1 s", -1.0), ("-0.1", -SUBTITLE_DELAY_STEP)] {
                            if ui.button(label).clicked() {
                                actions.push(Action::SubtitleDelayBy(step));
                            }
                        }
                        for (label, step) in [("+0.1", SUBTITLE_DELAY_STEP), ("+1 s", 1.0), ("+5 s", 5.0)] {
                            if ui.button(label).clicked() {
                                actions.push(Action::SubtitleDelayBy(step));
                            }
                        }
                        if ui.button("Reset").clicked() {
                            actions.push(Action::SubtitleDelayReset);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(format!("Size {:.0}%", state.subtitle_scale * 100.0));
                        if ui.button("Smaller").clicked() {
                            actions.push(Action::SubtitleScaleBy(-SUBTITLE_SCALE_STEP));
                        }
                        if ui.button("Bigger").clicked() {
                            actions.push(Action::SubtitleScaleBy(SUBTITLE_SCALE_STEP));
                        }
                        if ui.button("Reset").clicked() {
                            actions.push(Action::SubtitleScaleReset);
                        }
                    });
                }
            });
        });
        ui.add_enabled_ui(loaded, |ui| {
            let keep_open = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            egui::containers::menu::MenuButton::new("Picture").config(keep_open).ui(ui, |ui| {
                extras::picture_menu(ui, st, &mut actions);
            });
            ui.menu_button("Repeat section", |ui| extras::section_menu(ui, st, list.section_start, &mut actions));
            if !list.chapters.is_empty() {
                ui.menu_button("Chapters", |ui| extras::chapter_menu(ui, list.chapters, st.position, &mut actions));
            }
        });
        if ui.selectable_label(list.shuffle, "Shuffle").clicked() {
            actions.push(Action::ToggleShuffle);
        }
        if ui.button(list.repeat.label()).clicked() {
            actions.push(Action::CycleRepeat);
        }
        if ui
            .selectable_label(list.next_in_folder, "Next in folder")
            .on_hover_text("When a file opened on its own ends, play the next episode in its folder")
            .clicked()
        {
            actions.push(Action::ToggleNextInFolder);
        }
        ui.menu_button(list.sleep.label(), |ui| {
            for choice in SleepChoice::ALL {
                if ui.selectable_label(choice == SleepChoice::Off && list.sleep == Sleep::Off || choice == SleepChoice::EndOfFile && list.sleep == Sleep::EndOfFile, choice.label()).clicked() {
                    actions.push(Action::SetSleep(choice));
                    ui.close();
                }
            }
        });
        if ui.selectable_label(list.panel_open, "Playlist").clicked() {
            actions.push(Action::TogglePlaylistPanel);
        }
        if ui.button("Fullscreen").clicked() {
            actions.push(Action::ToggleFullscreen);
        }
        if ui.button("Mini").on_hover_text("Small window that stays on top (T)").clicked() {
            actions.push(Action::ToggleMini);
        }
        ui.menu_button("Updates", |ui| {
            let mut on = list.update_check;
            if ui.checkbox(&mut on, "Tell me when a new version is out").changed() {
                actions.push(Action::ToggleUpdateCheck);
            }
            if ui.button("Check now").clicked() {
                actions.push(Action::CheckForUpdate);
                ui.close();
            }
            ui.weak(format!("This version: {}", crate::update::CURRENT));
        });
        // Only for files with a picture, and "CPU" only once playback has really started: libmpv
        // reports the hardware decoder a moment after loading.
        let has_video = st.video_size.is_some();
        if loaded && has_video && (list.hardware.is_some() || st.position >= 2.0) {
            ui.weak(match list.hardware {
                Some(_) => "GPU decoding",
                None => "CPU decoding",
            })
            .on_hover_text(list.hardware.unwrap_or("software decoding"));
        }
    });
    actions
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
    fn the_moment_under_the_pointer_follows_the_bar() {
        assert_eq!(seconds_at(50.0, 0.0, 100.0, 200.0), 100.0);
        assert_eq!(seconds_at(-5.0, 0.0, 100.0, 200.0), 0.0, "left of the bar is the start");
        assert_eq!(seconds_at(500.0, 0.0, 100.0, 200.0), 200.0, "right of the bar is the end");
        assert_eq!(seconds_at(10.0, 5.0, 5.0, 200.0), 0.0, "a bar with no width");
        assert_eq!(seconds_at(10.0, 0.0, 100.0, 0.0), 0.0, "unknown duration");
        assert_eq!(seconds_at(f32::NAN, 0.0, 100.0, 200.0), 0.0);
    }
}
