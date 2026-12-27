//! Main window: video area + controls bar, driven by Claude A's `Player`.
//!
//! Per frame: `poll_events()` first, then `state()` (CONTEXT.md §4). Everything the user can do
//! becomes an [`Action`]; [`App::apply`] is the single place that calls the `Player`. If the
//! player cannot start (e.g. `libmpv-2.dll` missing), the reason is shown on screen and the window
//! still opens. The open dialog runs on its own thread, so the window never freezes.

mod actions;
mod controls;
mod extras;
mod folder;
mod hold;
mod mini;
mod playlist_panel;
mod sleep;
mod theme;
mod updates;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rust_vp_player::{Chapter, Player, PlayerError, PlayerEvent, Track, VOLUME_MAX, VOLUME_MIN};

use crate::media;
use crate::media_keys::{MediaKeys, NowPlaying};
use crate::online::{self, Hit};
use crate::playlist::Playlist;
use crate::settings::{self, ResumeEntry, Saver, Settings};
use crate::window;
use actions::{Action, SUBTITLE_EXTENSIONS, VIDEO_EXTENSIONS, is_subtitle_file};
use extras::Extra;
use hold::Hold;
use sleep::Sleep;

/// Seconds a plain arrow key seeks; with Shift it is the long jump.
const SEEK_STEP: f64 = 5.0;
const SEEK_STEP_LONG: f64 = 30.0;
/// Is Shift held right now? egui only hears about Shift when it is pressed while OUR window has
/// the keyboard focus. Files dragged in from Explorer are dropped with Shift pressed while Explorer
/// had the focus, so on Windows the key state is asked directly.
fn shift_held(egui_knows: bool) -> bool {
    egui_knows || os_shift_down()
}

#[cfg(windows)]
fn os_shift_down() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(virtual_key: i32) -> i16;
    }
    const VK_SHIFT: i32 = 0x10;
    // SAFETY: a plain query of the keyboard state with a valid virtual-key code; no pointers, no
    // state of ours is touched. The most significant bit (a negative value) means "down now".
    unsafe { GetAsyncKeyState(VK_SHIFT) < 0 }
}

#[cfg(not(windows))]
fn os_shift_down() -> bool {
    false
}

/// The window place is written to disk when it has been still for this long (not on every pixel of a drag).
const WINDOW_SAVE_DELAY: Duration = Duration::from_millis(1000);

/// In fullscreen the controls (and the mouse pointer) hide after the mouse has been still this long.
const FULLSCREEN_IDLE: Duration = Duration::from_millis(2500);
/// ...unless the pointer is this close to the bottom edge (points).
const FULLSCREEN_BOTTOM_ZONE: f32 = 150.0;
/// The same for the mini player.
const MINI_BOTTOM_ZONE: f32 = 70.0;
/// Percent per mouse-wheel notch over the picture.
const WHEEL_VOLUME_STEP: f64 = 5.0;

/// "Previous" restarts the playing file when it is further in than this many seconds.
const PREVIOUS_RESTARTS_AFTER: f64 = 3.0;
/// Percent per volume key press.
const VOLUME_STEP: f64 = 5.0;

type SubtitleLookup = (Receiver<Option<PathBuf>>, String);

/// The "Find subtitles online" window and what it is waiting for.
enum Online {
    Closed,
    /// Asking for the SubDL key.
    Key,
    /// Asked once: waiting for the user to agree to send the file name to SubDL.
    Consent,
    Searching(Receiver<Result<Vec<Hit>, String>>, PathBuf),
    Results(Vec<Hit>, PathBuf),
    Downloading(Receiver<Result<PathBuf, String>>),
}

type FolderScan = (Receiver<Vec<PathBuf>>, Vec<PathBuf>, Option<PathBuf>, bool);

pub struct App {
    player: Result<Player, PlayerError>,
    /// Last error to show the user (open failure or `PlayerEvent::Error`).
    notice: Option<String>,
    /// Receives the files chosen in the open/add dialog (`None` = cancelled).
    dialog: Option<Receiver<(DialogKind, Option<Vec<PathBuf>>)>>,
    controls: controls::ControlsState,
    playlist: Playlist,
    show_playlist: bool,
    settings: Settings,
    /// Writes `settings` on its own thread (None when there is no place to store them).
    saver: Option<Saver>,
    /// The file being opened and what was kept for it (where it was left off, its subtitle
    /// shift); applied once THAT file has loaded.
    pending_resume: Option<(String, ResumeEntry)>,
    /// A resume seek was made: keep the saved position until playback has got past it, so a
    /// seek that was ignored cannot make the next 5 s tick delete it.
    resume_guard: Option<f64>,
    /// The file being opened; if opening fails it leaves the recent list again.
    opening: Option<String>,
    /// The file that has finished loading (positions are only remembered for it).
    loaded_file: Option<String>,
    last_position_save: Instant,
    /// Audio and subtitle tracks of the loaded file; refreshed when the player says they changed.
    audio: Vec<Track>,
    subtitles: Vec<Track>,
    hardware: Option<String>,
    /// "Automatic" was chosen for the audio; reset for every new file.
    audio_auto: bool,
    /// A subtitle file dropped together with a video: loaded once that video has loaded.
    pending_subtitle: Option<PathBuf>,
    /// Files just dropped on the window while a playlist exists: waiting for "add or replace?".
    /// (the files, a subtitle file dropped with them).
    pending_drop: Option<(Vec<PathBuf>, Option<PathBuf>)>,
    /// A folder scan running on a worker thread: result, files dropped with it, subtitle, shift.
    scan: Option<FolderScan>,
    /// Looking for a subtitle beside the video that just loaded (worker thread), and for which file.
    subtitle_lookup: Option<SubtitleLookup>,
    /// The seek-bar preview picture as an egui texture, and the moment it shows.
    preview_texture: Option<(f64, egui::TextureHandle)>,
    online: Online,
    updates: updates::Updates,
    /// What is typed into the SubDL key box.
    key_input: String,
    /// The keyboard's media keys and the Windows media box (`None` where there is none).
    media_keys: Option<MediaKeys>,
    /// Files that later copies of the program hand over (see `instance.rs`).
    instance: Option<crate::instance::Listening>,
    started: Instant,
    last_forward: Option<Instant>,
    /// The name of a subtitle the app picked by itself (beside the video): if the player cannot read it,
    /// that is not worth a red message, only the ones the user chose are.
    auto_subtitle: Option<String>,
    /// Fullscreen: when the mouse last moved (the controls and the cursor hide after a pause).
    last_pointer_move: Instant,
    last_pointer_pos: Option<egui::Pos2>,
    /// The window moved or was resized at this moment, and the new place is not written yet.
    window_changed_at: Option<Instant>,
    /// The window title last set, so it is only sent when it changes.
    shown_title: String,
    /// The last file ended and the playlist had nothing after it: nothing is playing any more,
    /// even though libmpv keeps the last picture (`keep-open`). Adding files then starts them.
    finished: bool,
    /// The playlist came from opening one file, and the user has not edited it since.
    one_file_opened: bool,
    /// Looking for the next episode (worker thread): the answer, and the file that ended.
    next_episode: Option<folder::Lookup>,
    /// The sleep timer. Not kept after the app is closed.
    sleep: Sleep,
    /// The small always-on-top window.
    mini: mini::Mini,
    /// Space held for double speed.
    hold: Hold,
    /// Short messages and the half-set section to repeat.
    extras: extras::Extras,
}

/// How often the position of the playing file is remembered.
const POSITION_SAVE_EVERY: Duration = Duration::from_secs(5);

/// What a finished file dialog should do with its files.
#[derive(Clone, Copy)]
enum DialogKind {
    /// Replace the playlist and play.
    Open,
    /// Append to the playlist.
    Add,
    /// Load a subtitle file for the playing video.
    Subtitle,
}

impl App {
    /// `files` are the paths given on the command line (empty when started normally).
    pub fn new(
        ctx: &egui::Context,
        player: Result<Player, PlayerError>,
        media_keys: Option<MediaKeys>,
        files: Vec<PathBuf>,
        config: Option<PathBuf>,
        loaded: Option<settings::Loaded>,
        primary: crate::instance::Primary,
    ) -> Self {
        theme::apply(ctx);
        // Any seed will do for shuffling; the clock gives a different order every run.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        let (settings, saving_allowed, problem) = match loaded {
            Some(l) => (l.settings, l.saving_allowed, l.problem),
            None => (Settings::default(), false, None),
        };
        let mut app = Self {
            player,
            notice: problem,
            dialog: None,
            controls: controls::ControlsState::default(),
            playlist: Playlist::new(seed),
            show_playlist: files.len() > 1,
            // Never write over a settings file that could not be read (see `settings::load`).
            saver: config.filter(|_| saving_allowed).map(Saver::start),
            pending_resume: None,
            resume_guard: None,
            opening: None,
            loaded_file: None,
            last_position_save: Instant::now(),
            audio: Vec::new(),
            subtitles: Vec::new(),
            hardware: None,
            audio_auto: true,
            pending_subtitle: None,
            finished: false,
            one_file_opened: files.len() == 1,
            next_episode: None,
            sleep: Sleep::Off,
            mini: mini::Mini::default(),
            hold: Hold::default(),
            extras: extras::Extras::default(),
            last_pointer_move: Instant::now(),
            last_pointer_pos: None,
            shown_title: String::new(),
            window_changed_at: None,
            pending_drop: None,
            scan: None,
            subtitle_lookup: None,
            preview_texture: None,
            online: Online::Closed,
            updates: updates::Updates::new(),
            key_input: String::new(),
            media_keys,
            instance: Some(primary.listen({
                let ctx = ctx.clone();
                move || ctx.request_repaint()
            })),
            started: Instant::now(),
            last_forward: None,
            auto_subtitle: None,
            settings,
        };
        app.playlist.set_shuffle(app.settings.shuffle);
        app.playlist.set_repeat(app.settings.repeat);
        if let Ok(player) = &mut app.player {
            player.set_volume(app.settings.volume);
            player.set_muted(app.settings.muted);
            player.set_speed(app.settings.speed);
            player.set_subtitle_scale(app.settings.subtitle_scale);
            player.set_clear_voices(app.settings.clear_voices);
            player.set_fill(app.settings.fill);
        }
        if app.updates.automatic(ctx, &mut app.settings) {
            app.persist();
        }
        if !files.is_empty() {
            app.playlist.replace(files);
            app.play_current();
        }
        app
    }

    /// Writes the settings (on the saver's own thread).
    fn persist(&self) {
        if let Some(saver) = &self.saver {
            saver.save(&self.settings);
        }
    }

    /// Remembers where the playing file is, at most every few seconds. `force` skips the wait.
    fn remember_position(&mut self, force: bool) {
        if !force && self.last_position_save.elapsed() < POSITION_SAVE_EVERY {
            return;
        }
        // While another file is being opened the sound delay is already back at 0, but the rest still
        // belongs to the old file (its place was kept just before).
        if self.opening.is_some() {
            return;
        }
        self.last_position_save = Instant::now();
        let Ok(player) = &self.player else { return };
        let state = player.state();
        let Some(file) = state.file.map(|f| f.to_string_lossy().into_owned()) else { return };
        // Only for a file that has finished loading: right after opening, the numbers can still
        // belong to the previous file.
        if self.loaded_file.as_deref() != Some(file.as_str()) {
            return;
        }
        // After a resume seek, wait until playback has got to the saved place.
        if let Some(target) = self.resume_guard {
            if state.position + 5.0 < target {
                return;
            }
            self.resume_guard = None;
        }
        let moved = self.settings.record_position(&file, state.position, state.duration);
        // The subtitle shift is kept with the place, so the place is noted first.
        let shifted = self.settings.record_subtitle_delay(&file, state.subtitle_delay)
            | self.settings.record_audio_delay(&file, state.audio_delay);
        if moved || shifted {
            self.persist();
        }
    }

    /// Starts playing a file; a failure shows in the notice bar. `chosen` is true when the user
    /// picked this file (it goes into the recent list), false for the playlist moving on by itself.
    fn play(&mut self, path: &Path, chosen: bool) {
        self.notice = None;
        self.finished = false;
        self.hold.new_file();
        self.extras.section_start = None;
        // Keep where the file we are leaving was, before the numbers change.
        self.remember_position(true);
        if self.player.is_ok() {
            let name = path.to_string_lossy().into_owned();
            self.pending_resume = self.settings.resume_for(&name).map(|entry| (name.clone(), entry.clone()));
            self.resume_guard = None;
            if chosen {
                self.settings.add_recent(&name);
                self.persist();
            }
            self.opening = Some(name);
        }
        if let Ok(player) = &mut self.player {
            match player.open(path) {
                // At the end of a file libmpv pauses (`keep-open`) and stays paused for the next one.
                Ok(()) => {
                    player.play();
                    // The A key may have filled the screen for the last file only.
                    player.set_fill(self.settings.fill);
                }
                Err(error) => {
                    self.notice = Some(error.to_string());
                    // Nothing is being opened after all: as for a file that turns out to be unplayable.
                    self.pending_subtitle = None;
                    // Any other error is about the player, not the file: a libmpv that cannot be used.
                    if let Some(name) = self.opening.take()
                        && matches!(error, PlayerError::OpenFailed(_))
                        && self.settings.remove_recent(&name)
                    {
                        self.persist();
                    }
                }
            }
        }
    }

    fn play_current(&mut self) {
        if let Some(path) = self.playlist.current().map(Path::to_path_buf) {
            self.play(&path, true);
        }
    }

    fn play_selected(&mut self, path: Option<PathBuf>) {
        if let Some(path) = path {
            self.play(&path, true);
        }
    }

    /// Opens the system file dialog on a worker thread (a dialog on the UI thread would freeze the window).
    fn start_dialog(&mut self, ctx: &egui::Context, kind: DialogKind) {
        if self.dialog.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let dialog = match kind {
                DialogKind::Subtitle => rfd::FileDialog::new().add_filter("Subtitles", SUBTITLE_EXTENSIONS),
                DialogKind::Open | DialogKind::Add => rfd::FileDialog::new().add_filter("Video and audio", VIDEO_EXTENSIONS),
            }
            .add_filter("All files", &["*"]);
            let picked = match kind {
                DialogKind::Subtitle => dialog.pick_file().map(|f| vec![f]),
                DialogKind::Open | DialogKind::Add => dialog.pick_files(),
            };
            // The receiver may be gone if the app is closing; nothing to do then.
            let _ = tx.send((kind, picked));
            ctx.request_repaint();
        });
        self.dialog = Some(rx);
    }

    /// While the pointer is on the seek bar: asks the player for a picture of that moment and shows
    /// it above the bar with the time (the time alone until the first picture is ready).
    fn seek_preview(&mut self, ctx: &egui::Context) {
        let Some(hover) = self.controls.hover.take() else { return };
        let mut size = None;
        let mut chapter = None;
        if let Ok(player) = &mut self.player {
            let chapters = player.chapters();
            chapter = extras::chapter_at(chapters, hover.seconds).map(|index| extras::chapter_name(chapters, index));
            player.request_thumbnail(hover.seconds);
            if let Some(picture) = player.thumbnail() {
                size = Some(egui::vec2(picture.width as f32, picture.height as f32));
                // Uploaded only when the picture changed.
                if self.preview_texture.as_ref().map(|(time, _)| *time) != Some(picture.time) {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [picture.width as usize, picture.height as usize],
                        &picture.rgba,
                    );
                    let texture = ctx.load_texture("seek_preview", image, egui::TextureOptions::LINEAR);
                    self.preview_texture = Some((picture.time, texture));
                }
            }
        }
        let width = size.map_or(if chapter.is_some() { 160.0 } else { 70.0 }, |s| s.x) + 16.0;
        let screen = ctx.content_rect();
        let x = hover.x.clamp(screen.left() + width / 2.0, (screen.right() - width / 2.0).max(screen.left() + width / 2.0));
        let texture = size.and_then(|s| self.preview_texture.as_ref().map(|(_, t)| (t, s)));
        egui::Area::new(egui::Id::NULL.with("seek_preview"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(x, hover.bar_top - 6.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        if let Some((texture, size)) = texture {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(texture.id(), size)));
                        }
                        ui.label(controls::format_time(hover.seconds));
                        if let Some(name) = &chapter {
                            ui.add(egui::Label::new(name).truncate());
                        }
                    });
                });
            });
    }

    /// Looks for subtitles for `video` on a worker thread (only ever after the user asked).
    fn start_online_search(&mut self, ctx: &egui::Context, video: PathBuf) {
        let key = self.settings.subdl_key.clone();
        if key.is_empty() {
            return;
        }
        let name = video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let language = self.settings.online_language.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(online::search(&key, &name, &language));
            ctx.request_repaint();
        });
        self.online = Online::Searching(rx, video);
    }

    /// Downloads result `index` and saves it next to the video (worker thread).
    fn start_online_download(&mut self, ctx: &egui::Context, index: usize) {
        let Online::Results(hits, video) = &self.online else { return };
        let Some(hit) = hits.get(index) else { return };
        let (url, video) = (hit.url.clone(), video.clone());
        let language = self.settings.online_language.clone();
        let key = self.settings.subdl_key.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // For a series episode: the season and episode, to take the right file out of a season pack.
            let want = video.file_name().and_then(|n| online::guess_title(&n.to_string_lossy())).and_then(|g| g.episode);
            let result = online::download(&url, want, Some(&key)).and_then(|(extension, data)| {
                let path = online::output_path(&video, &language, &extension);
                std::fs::write(&path, data)
                    .map(|()| path)
                    .map_err(|_| "Could not save the subtitle next to the video (is the folder read-only?).".to_owned())
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.online = Online::Downloading(rx);
    }

    /// Picks up the answer of the online search or download, if it has come.
    fn poll_online(&mut self) -> Option<Action> {
        match &self.online {
            Online::Searching(rx, video) => match rx.try_recv() {
                Ok(Ok(hits)) => {
                    let video = video.clone();
                    self.online = Online::Results(hits, video);
                }
                Ok(Err(text)) => {
                    self.notice = Some(text);
                    self.online = Online::Closed;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.online = Online::Closed,
            },
            Online::Downloading(rx) => match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.online = Online::Closed;
                    return Some(Action::LoadSubtitle(path));
                }
                Ok(Err(text)) => {
                    self.notice = Some(text);
                    self.online = Online::Closed;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.online = Online::Closed,
            },
            _ => {}
        }
        None
    }

    /// The "Find subtitles online" window.
    fn online_window(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        if matches!(self.online, Online::Closed) {
            return actions;
        }
        egui::Window::new("Find subtitles online")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| match &self.online {
                Online::Closed => {}
                Online::Key => {
                    ui.label("Online subtitle search needs a free SubDL key. Make one in your account on subdl.com,");
                    ui.label("then paste it here. It is kept in your settings file on this PC.");
                    let field = egui::TextEdit::singleline(&mut self.key_input).password(true).hint_text("SubDL key");
                    let entered = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || entered {
                            actions.push(Action::OnlineKeySave);
                        }
                        if ui.button("Cancel").clicked() {
                            actions.push(Action::OnlineClose);
                        }
                    });
                }
                Online::Consent => {
                    ui.label("To find subtitles, rust-vp sends the name of the video file (not the video)");
                    ui.label("and the language you pick to SubDL (subdl.com), which also sees your internet address.");
                    ui.label("Nothing is sent unless you use this menu entry. Subtitles are saved next to the video.");
                    ui.horizontal(|ui| {
                        if ui.button("OK, go ahead").clicked() {
                            actions.push(Action::OnlineAgree);
                        }
                        if ui.button("Cancel").clicked() {
                            actions.push(Action::OnlineClose);
                        }
                    });
                }
                Online::Searching(..) | Online::Downloading(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if matches!(self.online, Online::Searching(..)) { "Searching..." } else { "Downloading..." });
                    });
                }
                Online::Results(hits, _) => {
                    let current = self.settings.online_language.as_str();
                    let shown = online::LANGUAGES.iter().find(|(code, _)| *code == current).map_or(current, |(_, name)| *name);
                    ui.horizontal(|ui| {
                        ui.label("Language:");
                        egui::ComboBox::from_id_salt("online_language").selected_text(shown).show_ui(ui, |ui| {
                            for (code, name) in online::LANGUAGES {
                                if ui.selectable_label(*code == current, *name).clicked() && *code != current {
                                    actions.push(Action::OnlineLanguage((*code).to_owned()));
                                }
                            }
                        });
                    });
                    ui.separator();
                    if hits.is_empty() {
                        ui.label("No subtitles found for this file name in that language.");
                    }
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for (index, hit) in hits.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.button("Use").clicked() {
                                    actions.push(Action::OnlineUse(index));
                                }
                                let hearing = if hit.hearing_impaired { " [HI]" } else { "" };
                                ui.label(format!("{:.0}%  {}{}", hit.score * 100.0, hit.release, hearing));
                            });
                        }
                    });
                    ui.separator();
                    if ui.button("Close").clicked() {
                        actions.push(Action::OnlineClose);
                    }
                }
            });
        actions
    }

    /// Files handed over by a second copy of the program: they play in this window, which comes to the front.
    /// Several files opened together (Explorer starts one copy per file) are added to each other, not replaced.
    fn poll_forwarded(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        let batches: Vec<Vec<PathBuf>> = self.instance.as_ref().map(|i| i.files.try_iter().collect()).unwrap_or_default();
        for files in batches {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if files.is_empty() {
                continue;
            }
            let together = self.started.elapsed() < Duration::from_secs(3)
                || self.last_forward.is_some_and(|at| at.elapsed() < Duration::from_millis(1500));
            self.last_forward = Some(Instant::now());
            actions.push(if together && !self.playlist.is_empty() { Action::AddFiles(files) } else { Action::OpenFiles(files) });
        }
        actions
    }

    fn poll_dialog(&mut self) -> Option<Action> {
        let rx = self.dialog.as_ref()?;
        match rx.try_recv() {
            Ok((kind, picked)) => {
                self.dialog = None;
                picked.filter(|files| !files.is_empty()).map(|files| match kind {
                    DialogKind::Open => Action::OpenFiles(files),
                    DialogKind::Add => Action::AddFiles(files),
                    DialogKind::Subtitle => files.into_iter().next().map_or(Action::SubtitleDialog, Action::LoadSubtitle),
                })
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.dialog = None;
                None
            }
        }
    }

    fn poll_scan(&mut self) -> Option<Action> {
        let (rx, ..) = self.scan.as_ref()?;
        let found = match rx.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        let (_, mut files, subtitle, shift) = self.scan.take()?;
        files.extend(found);
        if files.is_empty() {
            self.notice = Some("No video or audio files found in the dropped folder.".to_owned());
            return None;
        }
        self.notice = None;
        Some(Action::Dropped { files, folders: Vec::new(), subtitle, shift })
    }

    /// Takes in what the player reports: errors, a loaded file, the end of a file.
    fn poll_player(&mut self, ctx: &egui::Context) {
        // Drain events first, so `state()` below is fresh.
        let mut file_ended = false;
        let mut file_loaded = false;
        let mut settings_changed = false;
        if let Ok(player) = &mut self.player {
            for event in player.poll_events() {
                match event {
                    PlayerEvent::Error(text) if self.auto_subtitle.as_deref().is_some_and(|name| text.contains(name)) => {
                        // The subtitle found beside the video could not be read: skip it quietly.
                        self.auto_subtitle = None;
                    }
                    // A picture that fails says nothing about the file being opened.
                    PlayerEvent::Error(text) if text.starts_with("The picture could not be saved") => self.notice = Some(text),
                    PlayerEvent::Error(text) => {
                        self.notice = Some(text);
                        // The file being opened could not be played: do not keep offering it, and
                        // do not let a queued subtitle attach to whatever opens next.
                        if let Some(name) = self.opening.take() {
                            self.pending_subtitle = None;
                            if self.settings.remove_recent(&name) {
                                settings_changed = true;
                            }
                        }
                    }
                    PlayerEvent::FileLoaded => file_loaded = true,
                    PlayerEvent::EndOfFile => file_ended = true,
                    PlayerEvent::TracksChanged => {
                        self.audio = player.audio_tracks();
                        self.subtitles = player.subtitle_tracks();
                    }
                }
            }
            self.hardware = player.hardware_decoder();
            if let Some(folder) = player.take_saved_picture().as_deref().and_then(Path::parent) {
                self.extras.say(format!("Picture saved in {}", folder.display()));
            }
        }
        if settings_changed {
            self.persist();
        }
        if file_loaded {
            self.notice = None;
            self.opening = None;
            self.audio_auto = true;
            self.extras.section_start = None;
            if let Ok(player) = &mut self.player {
                self.loaded_file = player.state().file.map(|f| f.to_string_lossy().into_owned());
                // A picture of the previous file must never show for the new one.
                self.preview_texture = None;
                self.auto_subtitle = None;
                // What was kept for this file last time, if this is the file that was asked for.
                let loaded = self.loaded_file.as_deref();
                let resumed = self.pending_resume.take_if(|(name, _)| loaded == Some(name.as_str())).map(|(_, entry)| entry);
                // A subtitle shift fits one file, not the next one: each file gets its own back
                // (none, unless it was left off with one).
                let delay = resumed.as_ref().map_or(0.0, |entry| entry.subtitle_delay);
                if player.state().subtitle_delay != delay {
                    player.set_subtitle_delay(delay);
                }
                let delay = resumed.as_ref().map_or(0.0, |entry| entry.audio_delay);
                if player.state().audio_delay != delay {
                    player.set_audio_delay(delay);
                }
                // A subtitle given with the drop wins; otherwise look for one next to the video,
                // named like it. The folder is read on a worker thread (it may be a slow drive).
                if let Some(path) = self.pending_subtitle.take() {
                    self.subtitle_lookup = None;
                    if let Err(error) = player.add_subtitle_file(&path) {
                        self.notice = Some(error.to_string());
                    }
                } else if let Some(file) = self.loaded_file.clone() {
                    let (tx, rx) = mpsc::channel();
                    let (ctx2, video) = (ctx.clone(), PathBuf::from(&file));
                    std::thread::spawn(move || {
                        let _ = tx.send(media::find_subtitle(&video));
                        ctx2.request_repaint();
                    });
                    self.subtitle_lookup = Some((rx, file));
                }
                // Carry on where the file was left off last time.
                if let Some(entry) = resumed {
                    player.seek_to(entry.seconds);
                    self.resume_guard = Some(entry.seconds);
                }
            }
        }
        // The subtitle lookup finished: attach it, if that video is still the one playing.
        if let Some((rx, file)) = &self.subtitle_lookup {
            let found = match rx.try_recv() {
                Ok(found) => Some(found),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(None),
            };
            if let Some(found) = found {
                let current = self.loaded_file.as_deref() == Some(file.as_str());
                self.subtitle_lookup = None;
                if let (true, Some(path), Ok(player)) = (current, found, &mut self.player) {
                    self.auto_subtitle = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    if let Err(error) = player.add_subtitle_file(&path) {
                        self.auto_subtitle = None;
                        self.notice = Some(error.to_string());
                    }
                }
            }
        }
        if file_ended {
            // A finished file has nothing to resume. Then play what the playlist says comes next.
            if let Some(name) = self.loaded_file.take()
                && self.settings.forget_position(&name)
            {
                self.persist();
            }
            if self.sleep == Sleep::EndOfFile {
                // Wins over the playlist, repeat and the next episode.
                self.sleep = Sleep::Off;
                self.finished = true;
            } else if let Some(next) = self.playlist.on_end_of_file() {
                self.play(&next, false);
            } else {
                self.finished = true;
                self.find_next_episode(ctx);
            }
        }
        self.poll_next_episode();
    }

    /// Keyboard shortcuts (VLC-like) and dropped files.
    fn input_actions(ctx: &egui::Context) -> Vec<Action> {
        let mut out = Vec::new();
        ctx.input(|i| {
            // Folders cannot be played (and reading one must not happen on this thread); a drop is a
            // few paths the user just chose, so one quick check each is fine.
            let (folders, others): (Vec<PathBuf>, Vec<PathBuf>) = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .partition(|p| p.is_dir());
            let (subtitles, media): (Vec<PathBuf>, Vec<PathBuf>) = others.into_iter().partition(|p| is_subtitle_file(p));
            // A dropped subtitle file belongs to a video, not in the playlist. Dropped together with
            // videos, it goes to the new video, once that has loaded.
            if media.is_empty() && folders.is_empty() {
                out.extend(subtitles.into_iter().take(1).map(Action::LoadSubtitle));
            } else {
                // Holding Shift while dropping adds to the playlist instead of replacing it.
                let subtitle = subtitles.into_iter().next();
                out.push(Action::Dropped { files: media, folders, subtitle, shift: shift_held(i.modifiers.shift) });
            }
        });
        if ctx.egui_wants_keyboard_input() {
            return out;
        }
        ctx.input(|i| {
            // Ctrl+O and Ctrl+A are shortcuts; every other key must be pressed on its own, so that
            // Ctrl+P, Alt+F and friends keep their meaning for Windows.
            if i.modifiers.command && i.key_pressed(egui::Key::O) { out.push(Action::OpenDialog); }
            if i.modifiers.command && i.key_pressed(egui::Key::A) { out.push(Action::AddDialog); }
            if i.modifiers.command || i.modifiers.alt {
                return;
            }
            let seek = if i.modifiers.shift { SEEK_STEP_LONG } else { SEEK_STEP };
            if i.key_pressed(egui::Key::ArrowLeft) { out.push(Action::SeekBy(-seek)); }
            if i.key_pressed(egui::Key::ArrowRight) { out.push(Action::SeekBy(seek)); }
            if i.key_pressed(egui::Key::ArrowUp) { out.push(Action::VolumeBy(VOLUME_STEP)); }
            if i.key_pressed(egui::Key::ArrowDown) { out.push(Action::VolumeBy(-VOLUME_STEP)); }
            if i.key_pressed(egui::Key::M) { out.push(Action::ToggleMute); }
            if i.key_pressed(egui::Key::OpenBracket) { out.push(Action::StepSpeed(false)); }
            if i.key_pressed(egui::Key::CloseBracket) { out.push(Action::StepSpeed(true)); }
            // G: subtitles earlier, H: later (like VLC's G and H).
            // Shift makes the step ten times bigger (1 s instead of 0.1 s).
            let delay_step = if i.modifiers.shift { 1.0 } else { actions::SUBTITLE_DELAY_STEP };
            if i.key_pressed(egui::Key::G) { out.push(Action::SubtitleDelayBy(-delay_step)); }
            if i.key_pressed(egui::Key::H) { out.push(Action::SubtitleDelayBy(delay_step)); }
            if i.key_pressed(egui::Key::Equals) { out.push(Action::SetSpeed(1.0)); }
            if i.key_pressed(egui::Key::N) { out.push(Action::Next); }
            if i.key_pressed(egui::Key::P) { out.push(Action::Prev); }
            if i.key_pressed(egui::Key::L) { out.push(Action::TogglePlaylistPanel); }
            if i.key_pressed(egui::Key::S) { out.push(Action::ToggleShuffle); }
            if i.key_pressed(egui::Key::R) { out.push(Action::CycleRepeat); }
            if i.key_pressed(egui::Key::F) { out.push(Action::ToggleFullscreen); }
            if i.key_pressed(egui::Key::A) { out.push(Action::Extra(Extra::StepShape)); }
            if i.key_pressed(egui::Key::Z) { out.push(Action::Extra(Extra::StepZoom)); }
            if i.key_pressed(egui::Key::C) { out.push(Action::Extra(Extra::SavePicture)); }
            if i.key_pressed(egui::Key::B) { out.push(Action::Extra(Extra::StepSection)); }
            if i.key_pressed(egui::Key::PageDown) { out.push(Action::Extra(Extra::NextChapter)); }
            if i.key_pressed(egui::Key::PageUp) { out.push(Action::Extra(Extra::PreviousChapter)); }
            if i.key_pressed(egui::Key::T) { out.push(Action::ToggleMini); }
            if i.key_pressed(egui::Key::Escape) { out.push(Action::ExitFullscreen); }
        });
        out
    }

    /// Read from the window itself: the OS can change it (maximise, window-manager shortcuts).
    fn is_fullscreen(ctx: &egui::Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }

    fn set_fullscreen(ctx: &egui::Context, on: bool) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn leave_mini(&mut self, ctx: &egui::Context, fullscreen: bool) {
        for command in self.mini.leave(ctx.pixels_per_point(), fullscreen) {
            ctx.send_viewport_cmd(command);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        // Window-level actions work even when the player failed to start.
        match action {
            // From the mini player, F goes to fullscreen and Esc or T go back.
            Action::ToggleFullscreen if self.mini.is_on() => return self.leave_mini(ctx, true),
            Action::ToggleMini | Action::ExitFullscreen if self.mini.is_on() => return self.leave_mini(ctx, false),
            Action::ToggleMini => return self.mini.enter(&ctx.input(|i| i.viewport().clone())),
            Action::ToggleFullscreen => return Self::set_fullscreen(ctx, !Self::is_fullscreen(ctx)),
            Action::ExitFullscreen => {
                if Self::is_fullscreen(ctx) {
                    Self::set_fullscreen(ctx, false);
                }
                return;
            }
            Action::SubtitleDialog => return self.start_dialog(ctx, DialogKind::Subtitle),
            Action::OnlineFind => {
                // Only for the video that is playing.
                if let Some(video) = self.loaded_file.as_deref().map(PathBuf::from) {
                    if self.settings.subdl_key.is_empty() {
                        self.online = Online::Key;
                    } else if self.settings.online_subtitles {
                        self.start_online_search(ctx, video);
                    } else {
                        self.online = Online::Consent;
                    }
                }
                return;
            }
            Action::OnlineKey => {
                self.key_input.clear();
                self.online = Online::Key;
                return;
            }
            Action::OnlineKeySave => {
                if let Some(key) = online::clean_key(&self.key_input) {
                    self.settings.subdl_key = key;
                    self.key_input.clear();
                    self.persist();
                    self.online = Online::Closed;
                    // Carry on to the search, if a video is playing.
                    self.apply(ctx, Action::OnlineFind);
                }
                return;
            }
            Action::OnlineAgree => {
                self.settings.online_subtitles = true;
                self.persist();
                if let Some(video) = self.loaded_file.as_deref().map(PathBuf::from) {
                    self.start_online_search(ctx, video);
                } else {
                    self.online = Online::Closed;
                }
                return;
            }
            Action::OnlineLanguage(code) => {
                self.settings.online_language = code;
                self.persist();
                if let Some(video) = self.loaded_file.as_deref().map(PathBuf::from) {
                    self.start_online_search(ctx, video);
                }
                return;
            }
            Action::OnlineUse(index) => {
                self.start_online_download(ctx, index);
                return;
            }
            Action::OnlineClose => {
                self.online = Online::Closed;
                return;
            }
            Action::Dropped { files, folders, subtitle, shift } if !folders.is_empty() => {
                // Reading folders can take a while: do it off the UI thread.
                let (tx, rx) = mpsc::channel();
                let ctx2 = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(media::scan_folders(&folders));
                    ctx2.request_repaint();
                });
                self.scan = Some((rx, files, subtitle, shift));
                self.notice = Some("Looking for videos in the folder...".to_owned());
                return;
            }
            Action::Dropped { files, subtitle, shift, .. } => {
                if self.playlist.is_empty() {
                    self.apply(ctx, Action::OpenFiles(files));
                    self.pending_subtitle = subtitle;
                } else if shift {
                    self.apply(ctx, Action::AddFiles(files));
                } else {
                    // Something is in the playlist: do not guess, ask. The subtitle waits with the
                    // files, so cancelling forgets both.
                    self.pending_drop = Some((files, subtitle));
                }
                return;
            }
            Action::DropAdd => {
                if let Some((files, _)) = self.pending_drop.take() {
                    self.apply(ctx, Action::AddFiles(files));
                }
                return;
            }
            Action::DropReplace => {
                if let Some((files, subtitle)) = self.pending_drop.take() {
                    self.apply(ctx, Action::OpenFiles(files));
                    self.pending_subtitle = subtitle;
                }
                return;
            }
            Action::DropCancel => {
                self.pending_drop = None;
                return;
            }
            Action::OpenDialog => return self.start_dialog(ctx, DialogKind::Open),
            Action::AddDialog => return self.start_dialog(ctx, DialogKind::Add),
            Action::TogglePlaylistPanel => {
                self.show_playlist = !self.show_playlist;
                return;
            }
            // Playlist changes work on the list; only starting a file needs the player.
            Action::OpenFiles(files) => {
                self.one_file_opened = files.len() == 1;
                self.playlist.replace(files);
                self.show_playlist |= self.playlist.items().len() > 1;
                return self.play_current();
            }
            Action::AddFiles(files) => {
                // Nothing is playing when no file is loaded and none is being opened, or when the
                // last one has ended with nothing after it.
                let nothing_playing = self.opening.is_none()
                    && (self.finished || self.player.as_ref().map_or(true, |p| p.state().file.is_none()));
                self.one_file_opened = false;
                let first = self.playlist.add(files);
                self.show_playlist = true;
                if let (true, Some(first)) = (nothing_playing, first) {
                    let path = self.playlist.select(first);
                    self.play_selected(path);
                }
                return;
            }
            // Without a running player nothing can be played: leave the playlist alone.
            Action::Next | Action::Prev | Action::PlayIndex { .. } if self.player.is_err() => return,
            Action::PlayIndex { index, path } => {
                if self.playlist.items().get(index) != Some(&path) {
                    return;
                }
                let path = self.playlist.select(index);
                return self.play_selected(path);
            }
            Action::Next => {
                let path = self.playlist.next();
                return self.play_selected(path);
            }
            Action::Prev => {
                // Like most players: more than a few seconds in, "previous" restarts this file.
                let restart = self.player.as_ref().is_ok_and(|p| {
                    let state = p.state();
                    state.file.is_some() && state.position > PREVIOUS_RESTARTS_AFTER
                });
                if restart {
                    if let Ok(player) = &mut self.player {
                        player.seek_to(0.0);
                    }
                    return;
                }
                let path = self.playlist.prev();
                return self.play_selected(path);
            }
            Action::RemoveAt { index, path } => {
                if self.playlist.items().get(index) != Some(&path) {
                    return;
                }
                // Removing the entry that is playing means "I don't want this one": move on to the
                // next entry now, or stop if nothing follows. (If it had already ended, leave alone.)
                let playing_it = self.playlist.current_index() == Some(index)
                    && !self.finished
                    && self.player.as_ref().is_ok_and(|p| p.state().file.is_some());
                self.playlist.remove(index);
                self.one_file_opened = false;
                if playing_it {
                    match self.playlist.next() {
                        Some(next) => self.play(&next, false),
                        None => {
                            self.remember_position(true);
                            if let Ok(player) = &mut self.player {
                                player.stop();
                            }
                        }
                    }
                }
                return;
            }
            Action::MoveItem { from, to, path } => {
                if self.playlist.items().get(from) == Some(&path) {
                    self.playlist.move_item(from, to);
                    self.one_file_opened = false;
                }
                return;
            }
            Action::ClearPlaylist => {
                self.one_file_opened = false;
                return self.playlist.clear();
            }
            Action::ToggleNextInFolder => {
                self.settings.next_in_folder = !self.settings.next_in_folder;
                return self.persist();
            }
            Action::SetSleep(choice) => {
                self.sleep = Sleep::start(choice, Instant::now());
                return ctx.request_repaint();
            }
            Action::ClearHistory => {
                self.settings.clear_history();
                return self.persist();
            }
            Action::ToggleShuffle => {
                let on = !self.playlist.shuffle();
                self.playlist.set_shuffle(on);
                self.settings.shuffle = on;
                return self.persist();
            }
            Action::CycleRepeat => {
                let next = self.playlist.repeat().cycle();
                self.playlist.set_repeat(next);
                self.settings.repeat = next;
                return self.persist();
            }
            Action::ToggleUpdateCheck => {
                self.settings.update_check = !self.settings.update_check;
                self.updates.automatic(ctx, &mut self.settings);
                return self.persist();
            }
            Action::CheckForUpdate => return self.updates.check_now(ctx),
            Action::UpdateNow => return self.updates.update_now(ctx),
            Action::OpenReleasePage => return self.updates.open_page(),
            Action::DismissUpdate => return self.updates.dismiss(),
            Action::Extra(extra) => return self.apply_extra(extra),
            _ => {}
        }
        if matches!(action, Action::Stop) {
            self.remember_position(true);
            self.extras.section_start = None;
        }
        let Ok(player) = &mut self.player else { return };
        // Keys must not poke the player when nothing is loaded (the buttons are greyed out then).
        let loaded = player.state().file.is_some();
        match action {
            Action::SelectAudio(id) if loaded => {
                self.audio_auto = id.is_none();
                player.select_audio(id);
                self.audio = player.audio_tracks();
            }
            Action::SelectSubtitle(id) if loaded => {
                player.select_subtitle(id);
                self.subtitles = player.subtitle_tracks();
            }
            Action::LoadSubtitle(path) if loaded => {
                if let Err(error) = player.add_subtitle_file(&path) {
                    self.notice = Some(error.to_string());
                }
            }
            Action::SetSpeed(speed) => {
                self.hold.speed_chosen();
                player.set_speed(speed);
            }
            Action::SubtitleDelayBy(delta) => {
                player.set_subtitle_delay(actions::step_tenths(player.state().subtitle_delay, delta));
            }
            Action::SubtitleDelayReset => player.set_subtitle_delay(0.0),
            Action::SubtitleScaleBy(delta) => {
                player.set_subtitle_scale(actions::step_tenths(player.state().subtitle_scale, delta));
            }
            Action::SubtitleScaleReset => player.set_subtitle_scale(1.0),
            Action::StepSpeed(faster) => {
                self.hold.speed_chosen();
                let speed = player.state().speed;
                player.set_speed(actions::step_speed(speed, faster));
            }
            Action::TogglePause if loaded => player.toggle_pause(),
            Action::Stop if loaded => player.stop(),
            Action::SeekTo(seconds) if loaded => player.seek_to(seconds),
            Action::SeekBy(delta) if loaded => player.seek_by(delta),
            Action::SelectAudio(_) | Action::SelectSubtitle(_) | Action::LoadSubtitle(_) => {
                self.notice = Some("Open a video first.".to_owned());
            }
            Action::TogglePause | Action::Stop | Action::SeekTo(_) | Action::SeekBy(_) => {}
            Action::SetVolume(percent) => player.set_volume(percent.clamp(VOLUME_MIN, VOLUME_MAX)),
            Action::VolumeBy(delta) => {
                let volume = player.state().volume;
                player.set_volume((volume + delta).clamp(VOLUME_MIN, VOLUME_MAX));
            }
            Action::ToggleMute => {
                let muted = player.state().muted;
                player.set_muted(!muted);
            }
            // Handled above, before the player is needed: listing them keeps this match checked by
            // the compiler when a new action is added.
            Action::OpenDialog
            | Action::AddDialog
            | Action::SubtitleDialog
            | Action::OnlineFind
            | Action::OnlineAgree
            | Action::OnlineLanguage(_)
            | Action::OnlineUse(_)
            | Action::OnlineClose
            | Action::OnlineKey
            | Action::OnlineKeySave
            | Action::OpenFiles(_)
            | Action::AddFiles(_)
            | Action::PlayIndex { .. }
            | Action::Next
            | Action::Prev
            | Action::RemoveAt { .. }
            | Action::MoveItem { .. }
            | Action::ClearPlaylist
            | Action::ClearHistory
            | Action::ToggleShuffle
            | Action::CycleRepeat
            | Action::ToggleNextInFolder
            | Action::SetSleep(_)
            | Action::TogglePlaylistPanel
            | Action::Dropped { .. }
            | Action::DropAdd
            | Action::DropReplace
            | Action::DropCancel
            | Action::ToggleFullscreen
            | Action::ExitFullscreen
            | Action::ToggleUpdateCheck
            | Action::CheckForUpdate
            | Action::UpdateNow
            | Action::OpenReleasePage
            | Action::DismissUpdate
            | Action::Extra(_)
            | Action::ToggleMini => {}
        }
    }

    /// Runs before every `ui`, and on its own while the window is hidden or minimised: whatever
    /// must carry on then (the sleep timer, the player's news, the media keys) belongs here.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.sleep_tick(ctx);
        self.poll_player(ctx);
        self.hold_focus_check(ctx);
        let keys = self.media_keys.as_ref().map(MediaKeys::pressed).unwrap_or_default();
        for key in keys {
            let paused = self.player.as_ref().is_ok_and(|p| p.state().paused);
            if let Some(action) = actions::media_key_action(key, paused) {
                self.apply(ctx, action);
                ctx.request_repaint();
            }
        }
        let state = self.player.as_ref().ok().map(Player::state);

        // The window title shows what is playing.
        let title = match state.as_ref().and_then(|st| st.file.as_ref()).and_then(|f| f.file_name()) {
            Some(name) => format!("{} - rust-vp", name.to_string_lossy()),
            None => "rust-vp".to_owned(),
        };
        if title != self.shown_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.shown_title = title;
        }

        if let Some(media_keys) = &mut self.media_keys {
            media_keys.show(state.and_then(|st| {
                let title = st.file.as_ref()?.file_name()?.to_string_lossy().into_owned();
                Some(NowPlaying { title, playing: !st.paused })
            }));
        }
    }

    /// Frees the player now, while the window it draws into still exists (and, on systems where the
    /// video is drawn with OpenGL, eframe's GL context). Dropping it later could crash on exit.
    pub fn on_exit(&mut self) {
        // Remember where the file was left off, and wait for the settings to reach the disk.
        self.remember_position(true);
        if self.window_changed_at.take().is_some() {
            self.persist();
        }
        self.saver = None;
        self.media_keys = None;
        self.instance = None; // gives the place back to the next copy
        self.player = Err(PlayerError::NoGlContext); // placeholder: the window is closing
    }

    /// Shows the whole window once, and does what the user asked for.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();

        let state = self.player.as_ref().ok().map(Player::state);

        // Remember where the window is, once it has stopped moving.
        let info = ctx.input(|i| i.viewport().clone());
        let video = state.as_ref().and_then(|st| st.video_size);
        for command in self.mini.tick(&info, ctx.pixels_per_point(), video, Instant::now()) {
            ctx.send_viewport_cmd(command);
        }
        // Keep looking until the window has arrived, going in or coming back.
        if matches!(self.mini, mini::Mini::Entering(..)) || (!self.mini.is_on() && self.mini.hides_window()) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if !self.mini.hides_window()
            && let Some(now) = window::current(&info, self.settings.window.as_ref())
            && window::moved(self.settings.window.as_ref(), &now)
        {
            self.settings.window = Some(now);
            self.window_changed_at = Some(Instant::now());
        }
        if let Some(changed) = self.window_changed_at {
            if changed.elapsed() >= WINDOW_SAVE_DELAY {
                self.window_changed_at = None;
                self.persist();
            } else {
                ctx.request_repaint_after(WINDOW_SAVE_DELAY);
            }
        }

        // Has the mouse moved? (Fullscreen hides the controls and the pointer when it is still.)
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        if pointer != self.last_pointer_pos {
            self.last_pointer_pos = pointer;
            self.last_pointer_move = Instant::now();
        }
        if let Some(st) = &state {
            // The last file ended earlier, but the user has since started it again (seeked back
            // and pressed play): something is playing, so "add files" must not replace it.
            if self.finished && !st.paused && st.duration > 0.0 && st.position < st.duration - 1.0 {
                self.finished = false;
            }
            let speed = self.hold.lasting_speed(st.speed);
            // Volume, mute, speed and subtitle size are remembered as soon as they change.
            if (st.volume - self.settings.volume).abs() > 0.01
                || st.muted != self.settings.muted
                || (speed - self.settings.speed).abs() > 0.001
                || (st.subtitle_scale - self.settings.subtitle_scale).abs() > 0.001
                || st.clear_voices != self.settings.clear_voices
            {
                self.settings.volume = st.volume;
                self.settings.muted = st.muted;
                self.settings.speed = speed;
                self.settings.subtitle_scale = st.subtitle_scale;
                self.settings.clear_voices = st.clear_voices;
                self.persist();
            }
        }
        self.remember_position(false);

        let mut pending: Vec<Action> = Self::input_actions(&ctx);
        pending.extend(self.hold_tick(&ctx));
        pending.extend(self.poll_dialog());
        pending.extend(self.poll_scan());
        pending.extend(self.poll_online());
        pending.extend(self.poll_forwarded(&ctx));
        if self.updates.poll(&mut self.settings) {
            self.persist();
        }

        // Also a paused film, and the playlist, which is not kept: closing would lose the user's place.
        let in_use = state.as_ref().is_some_and(|st| st.file.is_some()) || !self.playlist.is_empty();
        self.updates.poll_download(&ctx, in_use);

        // Notice bar above the picture, so errors never cover the video.
        let startup_error = self.player.as_ref().err().map(ToString::to_string);
        if let Some(text) = startup_error.or_else(|| self.notice.clone()) {
            egui::Panel::top("notice").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(235, 110, 110), &text);
                    if self.player.is_ok() && ui.small_button("Dismiss").clicked() {
                        self.notice = None;
                    }
                });
            });
        }

        if let Some((files, _)) = &self.pending_drop {
            egui::Panel::top("drop").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{} dropped:", if files.len() == 1 { "1 file".to_owned() } else { format!("{} files", files.len()) }));
                    if ui.button("Add to playlist").clicked() {
                        pending.push(Action::DropAdd);
                    }
                    if ui.button("Replace playlist").clicked() {
                        pending.push(Action::DropReplace);
                    }
                    if ui.button("Cancel").clicked() {
                        pending.push(Action::DropCancel);
                    }
                });
            });
        }
        pending.extend(self.online_window(&ctx));
        let fullscreen = Self::is_fullscreen(&ctx);
        // Fullscreen: the controls float over the picture, shown while the mouse moves, while it
        // is near the bottom edge, or while a menu is open.
        let mini = self.mini.is_on();
        // The mini player floats its controls the same way, but only while the pointer is on it.
        let floating = fullscreen || mini;
        if !floating {
            pending.extend(self.updates.bar(ui));
        }
        let zone = if mini { MINI_BOTTOM_ZONE } else { FULLSCREEN_BOTTOM_ZONE };
        let near_bottom = pointer.is_some_and(|p| p.y > ctx.content_rect().bottom() - zone);
        let recently_moved = self.last_pointer_move.elapsed() < FULLSCREEN_IDLE && (!mini || pointer.is_some());
        let controls_visible = !floating || near_bottom || ctx.any_popup_open() || recently_moved;
        let chapters: &[Chapter] = self.player.as_ref().map_or(&[], Player::chapters);
        self.controls.chapter_marks = chapters.iter().map(|c| c.start).collect();
        let section = state.as_ref().and_then(|st| st.loop_range).map(|(a, b)| vec![a, b]);
        self.controls.section_marks = section.unwrap_or_else(|| self.extras.section_start.into_iter().collect());
        if floating {
            if controls_visible {
                // Look again when the idle time is up, even if nothing else wakes the window.
                ctx.request_repaint_after(FULLSCREEN_IDLE);
                let width = ctx.content_rect().width();
                egui::Area::new(egui::Id::unique("fullscreen_controls"))
                    .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(0.0, 0.0))
                    .order(egui::Order::Foreground)
                    .show(&ctx, |ui| {
                        egui::Frame::new().fill(egui::Color32::from_black_alpha(215)).inner_margin(8.0).show(ui, |ui| {
                            ui.set_width(width - 16.0);
                            if mini {
                                pending.extend(controls::show_mini(ui, state.as_ref(), &mut self.controls));
                                return;
                            }
                            pending.extend(self.updates.row(ui));
                            let info = controls::PlaylistInfo {
                                has_items: !self.playlist.is_empty(),
                                shuffle: self.playlist.shuffle(),
                                repeat: self.playlist.repeat(),
                                next_in_folder: self.settings.next_in_folder,
                                sleep: self.sleep,
                                panel_open: self.show_playlist,
                                update_check: self.settings.update_check,
                                recent: &self.settings.recent,
                                audio_auto: self.audio_auto,
                                audio: &self.audio,
                                subtitles: &self.subtitles,
                                hardware: self.hardware.as_deref(),
                                chapters,
                                section_start: self.extras.section_start,
                            };
                            pending.extend(controls::show(ui, state.as_ref(), &mut self.controls, &info));
                        });
                    });
            } else {
                // Idle: hide the mouse pointer too, like a cinema.
                ctx.set_cursor_icon(egui::CursorIcon::None);
            }
        }
        if !floating {
            egui::Panel::bottom("controls")
                .resizable(false)
                .show(ui, |ui| {
                    let info = controls::PlaylistInfo {
                        has_items: !self.playlist.is_empty(),
                        shuffle: self.playlist.shuffle(),
                        repeat: self.playlist.repeat(),
                                next_in_folder: self.settings.next_in_folder,
                                sleep: self.sleep,
                        panel_open: self.show_playlist,
                        update_check: self.settings.update_check,
                        recent: &self.settings.recent,
                        audio_auto: self.audio_auto,
                        audio: &self.audio,
                        subtitles: &self.subtitles,
                        hardware: self.hardware.as_deref(),
                        chapters,
                        section_start: self.extras.section_start,
                    };
                    pending.extend(controls::show(ui, state.as_ref(), &mut self.controls, &info));
                });
            if self.show_playlist {
                egui::Panel::right("playlist")
                    .default_size(300.0)
                    .size_range(220.0..=450.0)
                    .show(ui, |ui| pending.extend(playlist_panel::show(ui, &self.playlist)));
            }
        } else if !controls_visible {
            // Controls hidden (fullscreen): a half-finished seek drag must not fire later.
            self.controls.seek_preview = None;
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::BLACK)).show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            if let Ok(player) = &mut self.player {
                player.paint(ui, rect);
            }
            // Double-click the picture: fullscreen on / off. Mouse wheel over it: volume.
            // The mini player can also be moved by dragging the picture.
            let sense = if mini { egui::Sense::click_and_drag() } else { egui::Sense::click() };
            let picture = ui.interact(rect, egui::Id::unique("picture"), sense);
            if mini && picture.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if picture.double_clicked() {
                pending.push(Action::ToggleFullscreen);
            }
            if picture.hovered() {
                let wheel = ctx.input(|i| i.smooth_scroll_delta.y);
                if wheel.abs() > 0.5 {
                    pending.push(Action::VolumeBy(f64::from(wheel.signum()) * WHEEL_VOLUME_STEP));
                }
            }
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                ui.put(rect, egui::Label::new(egui::RichText::new("Drop a file to open it").size(22.0)));
            }
        });

        self.seek_preview(&ctx);
        self.extras.show_message(&ctx);
        for action in pending {
            self.apply(&ctx, action);
        }
    }
}
