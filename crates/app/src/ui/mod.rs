//! Main window: the picture, the bar under it, and what floats over them, driven by Claude A's `Player`.
//!
//! Per frame: `poll_events()` first, then `state()` (CONTEXT.md §4). Everything the user can do
//! becomes an [`Action`]; [`App::apply`] is the single place that calls the `Player`. If the
//! player cannot start (e.g. `libmpv-2.dll` missing), the reason is shown on screen and the window
//! still opens. The open dialog runs on its own thread, so the window never freezes.
//!
//! The window is laid out by hand, from the top: strips (errors, questions, news), the picture
//! with the playlist panel at its right, the bar. On Windows the video is a window of its own
//! above the interface, which only makes room for an `egui::Area`; so everything that lies over
//! the picture (popovers, the small window for online subtitles, short messages, the bar in
//! fullscreen) is one. How things look is in `theme.rs` (colours, sizes), `icons.rs` and `widgets.rs`.

mod actions;
mod bar;
mod extras;
mod folder;
mod hold;
mod icons;
mod links;
mod mini;
mod online_window;
mod playlist_panel;
mod popover;
mod sleep;
mod strips;
mod theme;
mod themes;
mod updates;
mod welcome;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rust_vp_player::{Chapter, Player, PlayerError, PlayerEvent, Track, VOLUME_MAX, VOLUME_MIN};

use rust_vp_player::{SUBTITLE_SCALE_MAX, SUBTITLE_SCALE_MIN};

use crate::media;
use crate::media_keys::{MediaKeys, NowPlaying};
use crate::online;
use crate::playlist::{Playlist, Repeat};
use crate::settings::{self, ResumeEntry, Saver, Settings};
use crate::window;
use actions::{Action, SUBTITLE_EXTENSIONS, VIDEO_EXTENSIONS, is_subtitle_file};
use extras::Extra;
use hold::Hold;
use icons::Icon;
use online_window::Online;
use playlist_panel::Tab;
use popover::Page;
use sleep::Sleep;
use theme::{PANEL_W, S2, S4};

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
/// A file without a picture gets its name shown over the black, once it has been loaded this long
/// (a film has no picture either for a moment after it loads).
const SOUND_CARD_AFTER: Duration = Duration::from_millis(700);
/// The picture keeps at least this much width when the playlist panel is open.
const PICTURE_MIN_WIDTH: f32 = 240.0;

/// "Previous" restarts the playing file when it is further in than this many seconds.
const PREVIOUS_RESTARTS_AFTER: f64 = 3.0;
/// Percent per volume key press.
const VOLUME_STEP: f64 = 5.0;

type SubtitleLookup = (Receiver<Option<PathBuf>>, String);

type FolderScan = (Receiver<Vec<PathBuf>>, Vec<PathBuf>, Option<PathBuf>, bool);

pub struct App {
    player: Result<Player, PlayerError>,
    /// Last error to show the user (open failure or `PlayerEvent::Error`).
    notice: Option<String>,
    /// Receives the files chosen in the open/add dialog (`None` = cancelled).
    dialog: Option<Receiver<(DialogKind, Option<Vec<PathBuf>>)>>,
    bar: bar::BarState,
    /// The page of the popover that is open (`None` = no popover).
    popover: Option<Page>,
    playlist: Playlist,
    show_playlist: bool,
    /// The list the playlist panel shows.
    tab: Tab,
    /// The user's own theme files.
    themes: themes::Themes,
    /// The name of the theme in use.
    theme_name: String,
    /// Why the chosen theme was not loaded at the start, until the user has read it.
    theme_problem: Option<String>,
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
    /// The last file asked for, when it could not be opened: the playlist must not call it playing.
    failed: Option<String>,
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
    /// "Clear history" was pressed: waiting for a yes, because it cannot be undone.
    asking_clear: bool,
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
    /// What is typed into the "Open a link" window (`None` = closed). Never saved.
    link_box: Option<String>,
    link_focus: bool,
    /// The channel list of the last link that was one. Never saved.
    channels: links::Channels,
    /// The key box has been given the keyboard (once, when it appears).
    key_asked: bool,
    /// When the playing file finished loading.
    loaded_at: Option<Instant>,
    /// Mouse-wheel movement over the picture that has not added up to a whole notch yet.
    wheel: f32,
    /// When the picture was last clicked.
    picture_click: Option<Instant>,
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

/// How far the mouse wheel was turned since the last frame, in notches. A touchpad gives parts of one.
fn wheel_notches(ctx: &egui::Context) -> f32 {
    let line = ctx.options(|options| options.input_options.line_scroll_speed).max(1.0);
    ctx.input(|i| {
        let turned = i.raw.events.iter().map(|event| match event {
            egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => delta.y / line,
            egui::Event::MouseWheel { delta, .. } => delta.y,
            _ => 0.0,
        });
        turned.sum()
    })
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
        // Any seed will do for shuffling; the clock gives a different order every run.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        let (settings, saving_allowed, problem) = match loaded {
            Some(l) => (l.settings, l.saving_allowed, l.problem),
            None => (Settings::default(), false, None),
        };
        // The look: the typeface, and the theme that was chosen. A theme file that has gone or
        // cannot be used any more is said so, and the app looks as it does when new.
        theme::install_fonts(ctx);
        let themes = themes::Themes::new(config.as_deref());
        let mut theme_problem = None;
        let (theme_name, colors) = themes.load(&settings.theme).unwrap_or_else(|why| {
            theme_problem = Some(format!("\u{201c}{}\u{201d} cannot be used: {why}. Midnight is shown instead.", settings.theme));
            ("Midnight".to_owned(), theme::MIDNIGHT)
        });
        theme::apply(ctx, &colors);
        let mut app = Self {
            player,
            notice: problem,
            dialog: None,
            bar: bar::BarState::default(),
            popover: None,
            playlist: Playlist::new(seed),
            show_playlist: files.len() > 1,
            tab: Tab::default(),
            themes,
            theme_name,
            theme_problem,
            // Never write over a settings file that could not be read (see `settings::load`).
            saver: config.filter(|_| saving_allowed).map(Saver::start),
            pending_resume: None,
            resume_guard: None,
            opening: None,
            failed: None,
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
            asking_clear: false,
            scan: None,
            subtitle_lookup: None,
            preview_texture: None,
            online: Online::Closed,
            updates: updates::Updates::new(),
            key_input: String::new(),
            link_box: None,
            link_focus: false,
            channels: links::Channels::default(),
            key_asked: false,
            loaded_at: None,
            wheel: 0.0,
            picture_click: None,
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

    /// Goes online: only ever called for a link the user has just opened or a channel picked.
    fn open_link(&mut self, link: &str) {
        let Ok(player) = &mut self.player else { return };
        self.notice = links::engine::open_link(player, link).err().map(|why| format!("{}: {why}", links::site(link)));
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
        self.failed = None;
        self.asking_clear = false;
        self.finished = false;
        self.hold.new_file();
        self.extras.section_start = None;
        // What is known about the picture belongs to the file we are leaving.
        self.loaded_at = None;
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
                    // The A key may have filled the window for the last file only.
                    player.set_fill(self.settings.fill);
                }
                Err(error) => {
                    self.notice = Some(error.to_string());
                    // Nothing is being opened after all: as for a file that turns out to be unplayable.
                    self.pending_subtitle = None;
                    // Any other error is about the player, not the file: a libmpv that cannot be used.
                    if let Some(name) = self.opening.take()
                        && matches!(error, PlayerError::OpenFailed(_))
                    {
                        if self.settings.remove_recent(&name) {
                            self.persist();
                        }
                        self.failed = Some(name);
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

    /// While the pointer is on the seek line: asks the player for a picture of that moment and shows
    /// it above the line with the time and the chapter (those alone until the first picture is ready).
    fn seek_preview(&mut self, ctx: &egui::Context) {
        const PICTURE_WIDTH: f32 = 190.0;
        let Some(hover) = self.bar.hover else { return };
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
        let c = theme::colors(ctx);
        // The time, and after it the chapter in a quieter colour, on one line.
        let mut job = egui::text::LayoutJob::default();
        let format = |color| egui::TextFormat { font_id: theme::Text::Caption.regular(), color, ..Default::default() };
        job.append(&bar::format_time(hover.seconds), 0.0, format(c.text));
        if let Some(name) = &chapter {
            job.append(&format!("  \u{b7}  {name}"), 0.0, format(c.text_2));
        }
        job.wrap = egui::text::TextWrapping { max_width: PICTURE_WIDTH - 2.0 * S2, max_rows: 1, break_anywhere: true, ..Default::default() };
        let words = ctx.fonts_mut(|fonts| fonts.layout_job(job));
        // As wide as the player's picture is shown, however large it comes.
        let picture = size.filter(|s| s.x > 0.0 && s.y > 0.0).map(|s| egui::vec2(PICTURE_WIDTH, (PICTURE_WIDTH * s.y / s.x).clamp(60.0, 150.0)));
        let texture = picture.and_then(|size| self.preview_texture.as_ref().map(|(_, texture)| (texture.id(), size)));
        let inner_width = if texture.is_some() { PICTURE_WIDTH } else { words.size().x + 2.0 * S2 };
        let width = inner_width + 8.0;
        let screen = ctx.content_rect();
        let x = hover.x.clamp(screen.left() + S2 + width / 2.0, (screen.right() - S2 - width / 2.0).max(screen.left() + S2 + width / 2.0));
        let id = egui::Id::unique("seek_preview");
        let before = ctx.memory(|memory| memory.area_rect(id)).map(|rect| rect.size());
        let area = egui::Area::new(id).order(egui::Order::Tooltip).interactable(false).fade_in(false).pivot(egui::Align2::CENTER_BOTTOM);
        let shown = area.fixed_pos(egui::pos2(x, hover.bar_top - 6.0)).show(ctx, |ui| {
            let frame = egui::Frame::new().fill(c.surface).stroke(egui::Stroke::new(1.0, c.line)).corner_radius(egui::CornerRadius::same(11)).inner_margin(3.0);
            frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                if let Some((texture, size)) = texture {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(texture, size)).corner_radius(egui::CornerRadius::same(8)));
                }
                let height = if texture.is_some() { 30.0 } else { 24.0 };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(inner_width, height), egui::Sense::hover());
                widgets::put(ui.painter(), rect.center(), egui::Align2::CENTER_CENTER, words);
            });
        });
        // Its size changed (the picture arrived): it was laid out for the old one, so look again.
        if before != Some(shown.response.rect.size()) {
            ctx.request_repaint();
        }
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
                            self.failed = Some(name);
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
                self.extras.say(Icon::Camera, format!("Picture saved in {}", folder.display()));
            }
        }
        if settings_changed {
            self.persist();
        }
        if file_loaded {
            self.notice = None;
            self.opening = None;
            self.audio_auto = true;
            self.loaded_at = Some(Instant::now());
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
            // Ctrl+O, Ctrl+A and Ctrl+N are shortcuts; every other key must be pressed on its own, so that
            // Ctrl+P, Alt+F and friends keep their meaning for Windows.
            if i.modifiers.command && i.key_pressed(egui::Key::O) { out.push(Action::OpenDialog); }
            if i.modifiers.command && i.key_pressed(egui::Key::A) { out.push(Action::AddDialog); }
            if i.modifiers.command && i.key_pressed(egui::Key::N) { out.push(Action::LinkBox); }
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
            // Esc closes what lies on top first: the small window, then a popover.
            Action::ExitFullscreen if !matches!(self.online, Online::Closed) => {
                self.online = Online::Closed;
                return;
            }
            Action::ExitFullscreen if self.link_box.is_some() => {
                self.link_box = None;
                return;
            }
            Action::ExitFullscreen if self.popover.is_some() => {
                self.popover = None;
                return;
            }
            // From the mini player, F goes to fullscreen and Esc or T go back.
            Action::ToggleFullscreen if self.mini.is_on() => return self.leave_mini(ctx, true),
            Action::ToggleMini | Action::ExitFullscreen if self.mini.is_on() => return self.leave_mini(ctx, false),
            Action::ToggleMini => {
                // The mini player has no room for a popover or for the small window (a download
                // that is under way still ends by itself).
                self.popover = None;
                self.link_box = None;
                if !matches!(self.online, Online::Downloading(_)) {
                    self.online = Online::Closed;
                }
                return self.mini.enter(&ctx.input(|i| i.viewport().clone()));
            }
            // Nor is one shown there: it must not wait, unseen, for the window to grow again.
            Action::ShowPage(Some(_)) if self.mini.is_on() => return,
            Action::ShowPage(page) => {
                // The themes folder is read when its page is turned to, not before.
                if page == Some(Page::Theme) && self.popover != page {
                    self.themes.refresh(ctx);
                }
                self.popover = page;
                return;
            }
            Action::ShowTab(tab) => {
                self.tab = tab;
                return;
            }
            Action::SetTheme(id) => {
                // Only a theme the Theme page has listed: its colours are known, nothing is read here.
                if let Some((name, colors)) = self.themes.known(&id) {
                    theme::apply(ctx, &colors);
                    self.theme_name = name;
                    self.theme_problem = None;
                    self.settings.theme = id;
                    self.persist();
                }
                return;
            }
            Action::OpenThemesFolder => return self.themes.open_folder(ctx),
            Action::LinkBox => {
                if !self.mini.is_on() {
                    self.popover = None;
                    self.link_box = Some(String::new());
                    self.link_focus = true;
                }
                return;
            }
            Action::LinkClose => {
                self.link_box = None;
                return;
            }
            Action::LinkOpen => {
                if let Some(link) = self.link_box.as_deref().and_then(links::clean_link) {
                    self.link_box = None;
                    self.open_link(&link);
                }
                return;
            }
            Action::PlayChannel(index) => {
                if let Some(link) = self.channels.pick(index).map(|channel| channel.link.clone()) {
                    self.open_link(&link);
                }
                return;
            }
            Action::DismissNotice => {
                self.notice = None;
                return;
            }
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
                        self.key_asked = false;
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
                self.key_asked = false;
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
                // A strip says that the folder is being read, for as long as that takes.
                self.scan = Some((rx, files, subtitle, shift));
                self.notice = None;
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
                self.asking_clear = true;
                return;
            }
            Action::ClearHistoryNo => {
                self.asking_clear = false;
                return;
            }
            Action::ClearHistoryYes => {
                self.asking_clear = false;
                self.settings.clear_history();
                return self.persist();
            }
            Action::ToggleShuffle => {
                let on = !self.playlist.shuffle();
                self.playlist.set_shuffle(on);
                self.settings.shuffle = on;
                self.extras.say(Icon::Shuffle, if on { "Shuffle on" } else { "Shuffle off" });
                return self.persist();
            }
            Action::CycleRepeat => {
                let next = self.playlist.repeat().cycle();
                self.playlist.set_repeat(next);
                self.settings.repeat = next;
                self.extras.say(if next == Repeat::One { Icon::RepeatOne } else { Icon::Repeat }, next.label());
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
            Action::SetSubtitleScale(scale) => player.set_subtitle_scale(scale.clamp(SUBTITLE_SCALE_MIN, SUBTITLE_SCALE_MAX)),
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
            // The bar has no room for the number: it shows over the picture for a moment.
            Action::SetVolume(percent) => {
                let volume = percent.clamp(VOLUME_MIN, VOLUME_MAX);
                player.set_volume(volume);
                self.extras.say(Icon::Volume, format!("Volume {volume:.0}%"));
            }
            Action::VolumeBy(delta) => {
                let volume = (player.state().volume + delta).clamp(VOLUME_MIN, VOLUME_MAX);
                player.set_volume(volume);
                self.extras.say(Icon::Volume, format!("Volume {volume:.0}%"));
            }
            Action::ToggleMute => {
                let muted = !player.state().muted;
                player.set_muted(muted);
                self.extras.say(if muted { Icon::Mute } else { Icon::Volume }, if muted { "Muted" } else { "Sound on" });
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
            | Action::ClearHistoryYes
            | Action::ClearHistoryNo
            | Action::ToggleShuffle
            | Action::CycleRepeat
            | Action::ToggleNextInFolder
            | Action::SetSleep(_)
            | Action::TogglePlaylistPanel
            | Action::ShowTab(_)
            | Action::LinkBox
            | Action::LinkClose
            | Action::LinkOpen
            | Action::PlayChannel(_)
            | Action::ShowPage(_)
            | Action::SetTheme(_)
            | Action::OpenThemesFolder
            | Action::DismissNotice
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
        if let Some(list) = self.player.as_mut().ok().and_then(links::engine::take_channels) {
            self.channels.set(list);
            self.tab = Tab::Links;
            self.show_playlist = true;
        }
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

    /// The strips above the picture, from the top of `rest` down: what went wrong, a folder being
    /// read, the question after a drop, news of a new version.
    fn strips(&mut self, ui: &mut egui::Ui, rest: &mut egui::Rect, floating: bool, mini: bool) -> Vec<Action> {
        use strips::{Strip, Tone};
        let mut actions = Vec::new();
        // What stopped the player from starting cannot be put away: nothing works without it.
        if let Err(error) = &self.player {
            let text = format!("{error}.");
            let strip = Strip { icon: Icon::Warning, tone: Tone::Problem, strong: "Nothing can be played:", text: &text, buttons: &[], close: None };
            strips::show(ui, "strip_player", rest, &strip);
        }
        if let Some(text) = self.notice.clone() {
            let strip = Strip { icon: Icon::Warning, tone: Tone::Problem, strong: "", text: &text, buttons: &[], close: Some("Close") };
            if strips::show(ui, "strip_notice", rest, &strip).close {
                actions.push(Action::DismissNotice);
            }
        }
        // Not `notice`: that one goes away as soon as a file plays, and this is not about a file.
        if let Some(text) = self.theme_problem.clone() {
            // The mini player has no room for the page with the themes.
            let buttons: &[(&str, bool)] = if mini { &[] } else { &[("Pick a theme", false)] };
            let strip = Strip { icon: Icon::Theme, tone: Tone::Plain, strong: "The theme was not loaded.", text: &text, buttons, close: Some("Close") };
            let clicks = strips::show(ui, "strip_theme", rest, &strip);
            if clicks.button.is_some() {
                actions.push(Action::ShowPage(Some(Page::Theme)));
            }
            if clicks.button.is_some() || clicks.close {
                self.theme_problem = None;
            }
        }
        if self.scan.is_some() {
            let strip = Strip { icon: Icon::Search, tone: Tone::Plain, strong: "", text: "Looking for videos in the folder\u{2026}", buttons: &[], close: None };
            strips::show(ui, "strip_scan", rest, &strip);
        }
        if let Some((files, _)) = &self.pending_drop {
            let text = format!("{} dropped. Add to the playlist, or play instead of it?", playlist_panel::count_words(files.len()));
            let buttons = [("Add to playlist", true), ("Replace playlist", false)];
            let strip = Strip { icon: Icon::Open, tone: Tone::Plain, strong: "", text: &text, buttons: &buttons, close: Some("Cancel") };
            let clicks = strips::show(ui, "strip_drop", rest, &strip);
            match clicks.button {
                Some(0) => actions.push(Action::DropAdd),
                Some(_) => actions.push(Action::DropReplace),
                None if clicks.close => actions.push(Action::DropCancel),
                None => {}
            }
        }
        if self.asking_clear {
            let text = "Forget the recent files and where each one was left off? This cannot be undone.";
            let buttons = [("Clear history", false), ("Keep", true)];
            let strip = Strip { icon: Icon::Warning, tone: Tone::Plain, strong: "", text, buttons: &buttons, close: None };
            match strips::show(ui, "strip_clear", rest, &strip).button {
                Some(0) => actions.push(Action::ClearHistoryYes),
                Some(_) => actions.push(Action::ClearHistoryNo),
                None => {}
            }
        }
        // News can wait until the picture is not all there is, unless the user asked for it.
        if let Some(note) = self.updates.note().filter(|note| !floating || (note.wanted && !self.mini.is_on())) {
            let mut buttons = Vec::new();
            let mut answers = Vec::new();
            if let Some(words) = note.install {
                buttons.push((words, true));
                answers.push(Action::UpdateNow);
            }
            if note.offer {
                buttons.push(("Open the release page", note.install.is_none()));
                answers.push(Action::OpenReleasePage);
            }
            let close = Some(if note.running { "Cancel" } else { "Close" });
            let strip = Strip { icon: Icon::Update, tone: Tone::News, strong: &note.strong, text: note.text, buttons: &buttons, close };
            let clicks = strips::show(ui, "strip_update", rest, &strip);
            if let Some(index) = clicks.button {
                actions.push(answers.swap_remove(index));
            }
            if clicks.close {
                actions.push(Action::DismissUpdate);
            }
        }
        actions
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
        if let Some(problem) = self.themes.poll() {
            self.notice = Some(problem);
        }

        // Also a paused film, and the playlist, which is not kept: closing would lose the user's place.
        let in_use = state.as_ref().is_some_and(|st| st.file.is_some()) || !self.playlist.is_empty();
        self.updates.poll_download(&ctx, in_use);

        let fullscreen = Self::is_fullscreen(&ctx);
        let mini = self.mini.is_on();
        // In fullscreen and in the mini player the bar floats over the picture, and hides.
        let floating = fullscreen || mini;
        let loaded = state.as_ref().is_some_and(|st| st.file.is_some());

        // The window from the top: strips, so that errors never cover the picture...
        let full = ctx.content_rect();
        let mut rest = full;
        pending.extend(self.strips(ui, &mut rest, floating, mini));
        pending.extend(self.online_window(&ctx));
        if let Some(text) = &mut self.link_box {
            pending.extend(links::window(&ctx, text, &mut self.link_focus));
        }

        // ...and at the bottom the bar. Floating, it shows while the mouse moves, while it is near
        // the bottom edge, or while something is open; in the mini player only while the pointer is on it.
        let zone = if mini { MINI_BOTTOM_ZONE } else { FULLSCREEN_BOTTOM_ZONE };
        let near_bottom = pointer.is_some_and(|p| p.y > full.bottom() - zone);
        let recently_moved = self.last_pointer_move.elapsed() < FULLSCREEN_IDLE && (!mini || pointer.is_some());
        let something_open = self.popover.is_some() || !matches!(self.online, Online::Closed) || self.link_box.is_some() || ctx.any_popup_open();
        let controls_visible = !floating || near_bottom || something_open || recently_moved;
        self.bar.chapter_marks = self.player.as_ref().map_or(&[][..], Player::chapters).iter().map(|c| c.start).collect();
        self.bar.section = match state.as_ref().and_then(|st| st.loop_range) {
            Some((start, end)) => Some((start, Some(end))),
            None => self.extras.section_start.map(|start| (start, None)),
        };
        let bar_rect = bar::place(rest, mini);
        let bar_info = bar::BarInfo {
            state: state.as_ref(),
            has_list: self.playlist.items().len() > 1,
            page: self.popover,
            panel_open: self.show_playlist,
            subtitles_on: self.subtitles.iter().any(|track| track.selected),
            sleep: self.sleep,
            fullscreen,
        };
        // Where popovers hang from.
        let mut bar_top = rest.bottom();
        if !floating {
            pending.extend(bar::show(ui, bar_rect, &bar_info, &mut self.bar));
            rest.max.y = bar_rect.top();
            bar_top = bar_rect.top();
            if self.show_playlist && rest.width() >= PICTURE_MIN_WIDTH + PANEL_W {
                let panel = egui::Rect::from_min_max(egui::pos2(rest.right() - PANEL_W, rest.top()), rest.max);
                rest.max.x = panel.left();
                let panel_info = playlist_panel::PanelInfo {
                    playlist: &self.playlist,
                    failed: self.failed.as_deref(),
                    tab: self.tab,
                    recent: &self.settings.recent,
                    resume: &self.settings.resume,
                    next_in_folder: self.settings.next_in_folder,
                    can_play: self.player.is_ok(),
                };
                pending.extend(playlist_panel::show(ui, panel, &panel_info, &mut self.channels));
            }
        } else if controls_visible {
            // Look again when the idle time is up, even if nothing else wakes the window.
            ctx.request_repaint_after(FULLSCREEN_IDLE);
            bar_top = bar_rect.top();
            let area = egui::Area::new(egui::Id::unique("floating_bar")).order(egui::Order::Foreground).fade_in(false).fixed_pos(bar_rect.min);
            area.show(&ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(bar_rect.size(), egui::Sense::hover());
                pending.extend(if mini { bar::show_mini(ui, rect, state.as_ref(), &mut self.bar) } else { bar::show(ui, rect, &bar_info, &mut self.bar) });
            });
        } else {
            // Idle: hide the mouse pointer too, like a cinema. A half-finished seek drag must not fire later.
            ctx.set_cursor_icon(egui::CursorIcon::None);
            self.bar.seek_preview = None;
            self.bar.hover = None;
        }

        // The picture takes what is left.
        let picture = rest;
        let dragging = ctx.input(|i| i.raw.hovered_files.len());
        // A file with sound only has been playing for a moment: its name shows, not plain black.
        let sound_only = dragging == 0
            && state.as_ref().is_some_and(|st| st.file.is_some() && st.video_size.is_none())
            && self.loaded_at.is_some_and(|since| match SOUND_CARD_AFTER.checked_sub(since.elapsed()) {
                Some(wait) => {
                    ctx.request_repaint_after(wait);
                    false
                }
                None => true,
            });
        // The video is a window of its own above everything drawn here. For sound it has nothing
        // to show (Windows paints it grey), so it goes just outside the program's window and the
        // name is drawn where it was. A card floating over it would do too, but would keep the
        // window redrawing.
        let video = if sound_only { egui::Rect::from_min_size(full.min - egui::Vec2::splat(2.0 * S2), egui::Vec2::splat(S2)) } else { picture };
        match &mut self.player {
            Ok(player) => player.paint(ui, video),
            Err(_) => {
                ui.painter().rect_filled(picture, egui::CornerRadius::ZERO, theme::LETTERBOX);
            }
        }
        // Black as well while a file is being opened, and behind the name of a file with sound only.
        if sound_only || (!loaded && self.opening.is_some()) {
            ui.painter().rect_filled(picture, egui::CornerRadius::ZERO, theme::LETTERBOX);
        }
        // Double-click the picture: fullscreen on / off. Mouse wheel over it: volume.
        // The mini player can also be moved by dragging the picture.
        let sense = if mini { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let on_picture = ui.interact(picture, egui::Id::unique("picture"), sense);
        if mini && on_picture.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if on_picture.clicked() {
            // egui counts two clicks in one place as a double click wherever the first one went:
            // on a row of the start screen it opened a file, and must not fill the screen as well.
            let wait = ctx.options(|o| o.input_options.max_double_click_delay) + 0.05;
            let twice = on_picture.double_clicked() && self.picture_click.is_some_and(|at| at.elapsed().as_secs_f64() <= wait);
            self.picture_click = (!twice).then(Instant::now);
            if twice {
                pending.push(Action::ToggleFullscreen);
            }
        }
        if on_picture.hovered() {
            // One step for every whole notch of the wheel, however many frames the turn is spread over.
            self.wheel += wheel_notches(&ctx);
            let notches = self.wheel.trunc();
            if notches != 0.0 {
                self.wheel -= notches;
                pending.push(Action::VolumeBy(f64::from(notches) * WHEEL_VOLUME_STEP));
            }
        } else {
            self.wheel = 0.0;
        }
        if !loaded {
            // Not while a file is being opened: the start screen would only flash by.
            if self.opening.is_none() {
                let welcome = welcome::WelcomeInfo { recent: &self.settings.recent, resume: &self.settings.resume, can_play: self.player.is_ok(), dragging };
                pending.extend(welcome::show(ui, picture, &welcome));
            }
        } else if dragging > 0 {
            welcome::drop_card(&ctx, picture, dragging);
        } else if sound_only && let Some(file) = state.as_ref().and_then(|st| st.file.as_deref()) {
            welcome::sound_card(ui, picture, file);
        }

        // What floats over the picture: a popover above the bar's right end...
        if let Some(page) = self.popover.filter(|_| !mini) {
            let chapters: &[Chapter] = self.player.as_ref().map_or(&[], Player::chapters);
            let popover_info = popover::PopoverInfo {
                state: state.as_ref(),
                audio: &self.audio,
                audio_auto: self.audio_auto,
                subtitles: &self.subtitles,
                chapters,
                section_start: self.extras.section_start,
                hardware: self.hardware.as_deref(),
                sleep: self.sleep,
                update_check: self.settings.update_check,
                theme: &self.settings.theme,
                theme_name: &self.theme_name,
                themes: &self.themes.found,
                has_themes_folder: self.themes.has_folder(),
                has_key: !self.settings.subdl_key.is_empty(),
            };
            let anchor = egui::pos2(full.right() - S2, bar_top - S2);
            let room = bar_top - S2 - (rest.top() + S2);
            pending.extend(popover::show(&ctx, page, anchor, room, &popover_info, &self.bar.popover_buttons));
        }
        // ...the picture preview above the seek line, and short messages in the top left corner
        // (in fullscreen under the name of the file, which shows with the bar).
        self.seek_preview(&ctx);
        let mut corner = picture.min + egui::vec2(S4, S4);
        if fullscreen
            && controls_visible
            && let Some(name) = state.as_ref().and_then(|st| st.file.as_deref()).and_then(Path::file_stem)
        {
            corner.y = extras::card(&ctx, "fullscreen_title", corner, None, &name.to_string_lossy()).bottom() + S2;
        }
        self.extras.show_message(&ctx, corner);
        for action in pending {
            self.apply(&ctx, action);
        }
    }
}
