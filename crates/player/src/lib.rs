//! rust-vp-player: the playback engine behind rust-vp.
//!
//! This is the public contract from `CONTEXT.md` section 4. Claude B's UI talks to the player
//! only through [`Player`].
//!
//! **Milestone 1:** the player loads `libmpv-2.dll` (from the program's own folder) and starts
//! libmpv, so [`Player::open`], play/pause, seeking, volume, mute, speed and [`Player::paint`]
//! really work. On Windows (`Player::for_window`) libmpv draws into its own child window with
//! Direct3D, which [`Player::paint`] places over the given rectangle, and it is only started when
//! the first file is opened; elsewhere (`Player::new`) it draws through an OpenGL render context.
//!
//! **Milestone 2:** audio and subtitle tracks ([`Player::audio_tracks`],
//! [`Player::subtitle_tracks`], [`Player::select_audio`], [`Player::select_subtitle`],
//! [`Player::add_subtitle_file`]) and [`Player::hardware_decoder`].
//!
//! **RTX upscaling** (Windows, NVIDIA cards): [`Player::set_rtx_upscaling`], [`Player::rtx_status`].
//!
//! Conventions:
//! - Nothing here waits for libmpv. Commands are queued; what happened comes back through
//!   [`Player::poll_events`] and the cached values of [`Player::state`].
//! - [`Player::open`] returning `Ok` only means "queued". The outcome arrives as
//!   [`PlayerEvent::FileLoaded`] or [`PlayerEvent::Error`].
//! - [`PlaybackState::duration`] of `0.0` means "unknown / nothing loaded".
//! - [`Player::set_volume`] and [`Player::set_speed`] clamp to their documented ranges.
//! - Call [`Player::poll_events`] once per frame, **before** reading [`Player::state`].

#![warn(missing_docs)]

mod ahead;
#[cfg(windows)]
mod embed;
#[cfg(windows)]
mod hdr;
mod hevc;
mod keyframe;
mod mpv;
mod rtx;
mod thumbs;
#[cfg(not(windows))]
mod video;

pub use rtx::RtxStatus;

use std::ffi::c_int;
use std::fmt;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// After a seek, how long older position reports from libmpv are ignored (unless libmpv says
/// earlier that the seek is done), so the position does not jump back before it moves on.
const SEEK_HOLD: Duration = Duration::from_millis(400);

/// How long after the last preview request the finished previews of the file are kept.
const PREVIEW_IDLE: Duration = Duration::from_secs(5);

/// Lowest accepted volume, in percent.
pub const VOLUME_MIN: f64 = 0.0;
/// Highest accepted volume, in percent (mpv is told `volume-max=150`).
pub const VOLUME_MAX: f64 = 150.0;
/// Slowest accepted playback speed.
pub const SPEED_MIN: f64 = 0.25;
/// Fastest accepted playback speed.
pub const SPEED_MAX: f64 = 4.0;
/// Largest accepted subtitle shift towards earlier, in seconds (negative).
pub const SUBTITLE_DELAY_MIN: f64 = -60.0;
/// Largest accepted subtitle shift towards later, in seconds.
pub const SUBTITLE_DELAY_MAX: f64 = 60.0;
/// Smallest accepted subtitle size factor (1.0 = normal).
pub const SUBTITLE_SCALE_MIN: f64 = 0.3;
/// Largest accepted subtitle size factor (1.0 = normal).
pub const SUBTITLE_SCALE_MAX: f64 = 3.0;

/// Largest accepted sound shift towards earlier, in seconds (negative).
pub const AUDIO_DELAY_MIN: f64 = -10.0;
/// Largest accepted sound shift towards later, in seconds.
pub const AUDIO_DELAY_MAX: f64 = 10.0;
/// Largest accepted zoom factor (1.0 = the whole picture); see [`Player::set_zoom`].
pub const ZOOM_MAX: f64 = 3.0;
/// Shortest section [`Player::set_loop`] accepts, in seconds.
pub const LOOP_MIN: f64 = 0.5;

/// The sound filter behind [`Player::set_clear_voices`]: sound above -24 dB is turned down to a
/// quarter of its excess, then everything is raised by 10 dB, and a limiter catches the peaks. The
/// loudest channel counts: in surround sound speech is often in one of six, and an average misses it.
const CLEAR_VOICES_FILTER: &str = "lavfi=[acompressor=threshold=0.063:ratio=4:attack=20:release=300:makeup=3.16:link=maximum,alimiter=limit=0.95:level=disabled]";

/// How the picture is drawn when the processor has to decode a large one (see
/// [`Cache::wants_light_drawing`]). libmpv's usual way keeps several more copies of the full-size
/// picture for a slightly smoother result. Nearly the same as libmpv's own profile `fast`.
const LIGHT_DRAWING: &[(&str, &str)] = &[
    ("scale", "bilinear"),
    ("dscale", "bilinear"),
    ("correct-downscaling", "no"),
    ("linear-downscaling", "no"),
    ("sigmoid-upscaling", "no"),
];

/// How libmpv draws the picture on Windows. The usual way, tried and light on memory.
#[cfg(windows)]
const USUAL_OUTPUT: &str = "gpu";
/// The same while HDR is switched on for a screen (issue 136): libmpv's newer way of drawing. It asks
/// Windows for every frame what the screen can show, brings HDR films down to that brightness and no
/// further, tells the screen about it, and follows when the window moves to another screen or HDR is
/// switched off. If it cannot start, libmpv takes the usual way.
#[cfg(windows)]
const HDR_OUTPUT: &str = "gpu-next,gpu";

/// How long a file plays at least before it is judged by [`Cache::wants_light_drawing`]: by then libmpv has
/// settled on a decoder.
const DECODER_SETTLED: Duration = Duration::from_millis(500);

/// The request id of the `loadfile` command, so that its answer can be told apart from the
/// answers to seeks and the like.
const OPEN_REQUEST: u64 = 1;

/// The request id of the `sub-add` command, for the same reason.
const SUBTITLE_REQUEST: u64 = 2;

/// The request id of the command that switches the clear-voices filter on.
const VOICES_REQUEST: u64 = 3;

/// The request id of the command that puts the filter for RTX upscaling in place.
const RTX_REQUEST: u64 = 4;

/// Request ids from here on belong to saved pictures, one id for each.
const FIRST_PICTURE_REQUEST: u64 = 1000;

/// One chapter of the loaded file.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    /// The chapter's title, if the file has one.
    pub title: Option<String>,
    /// Where it starts, in seconds. Pass it to [`Player::seek_to`] to jump there.
    pub start: f64,
}

/// One audio or subtitle track of the loaded file.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The id to pass to [`Player::select_audio`] / [`Player::select_subtitle`].
    pub id: i64,
    /// The track's title, if the file has one.
    pub title: Option<String>,
    /// The track's language code (for example `eng`), if known.
    pub lang: Option<String>,
    /// The track's codec, if known.
    pub codec: Option<String>,
    /// Whether this is the track of its kind that is playing (or shown) now.
    pub selected: bool,
}

/// A small picture of one moment of the loaded video, for a seek-bar preview.
#[derive(Debug, Clone, PartialEq)]
pub struct Thumbnail {
    /// The moment it was asked for, in seconds. The picture is of the nearest key frame, which
    /// can be a second or two away from it.
    pub time: f64,
    /// Width in pixels (a multiple of 16, between 96 and 256).
    pub width: u32,
    /// Height in pixels (90).
    pub height: u32,
    /// `width * height * 4` bytes: red, green, blue, alpha (always 255) per pixel, row by row
    /// from the top. It can be handed straight to egui's `ColorImage::from_rgba_unmultiplied`.
    pub rgba: Vec<u8>,
}

/// A cheap snapshot of the player's cached values.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackState {
    /// The loaded file, if any.
    pub file: Option<PathBuf>,
    /// Current position in seconds.
    pub position: f64,
    /// Length in seconds; `0.0` means unknown or nothing loaded.
    pub duration: f64,
    /// Whether playback is paused. Reads `true` while no file is loaded.
    pub paused: bool,
    /// Volume in percent, `0.0..=150.0`.
    pub volume: f64,
    /// Whether sound is muted.
    pub muted: bool,
    /// Playback speed, `0.25..=4.0`.
    pub speed: f64,
    /// Width and height of the video picture, once known. RTX upscaling does not change it.
    pub video_size: Option<(u32, u32)>,
    /// Subtitle shift in seconds (positive = later), `-60.0..=60.0`; `0.0` by default.
    pub subtitle_delay: f64,
    /// Subtitle text size factor, `0.3..=3.0`; `1.0` is normal. It scales text subtitles (such as
    /// `.srt`), not picture-based ones (such as DVD or Blu-ray subtitles).
    pub subtitle_scale: f64,
    /// Sound shift in seconds (positive = later), `-10.0..=10.0`; `0.0` by default.
    pub audio_delay: f64,
    /// Whether quiet speech is lifted and loud scenes are softened.
    pub clear_voices: bool,
    /// Whether the picture is cropped to fill the window.
    pub fill: bool,
    /// Zoom into the middle of the picture, `1.0..=3.0`; `1.0` shows all of it.
    pub zoom: f64,
    /// The forced picture shape (width divided by height); `None` = as the file says.
    pub aspect: Option<f64>,
    /// The section being repeated, as start and end in seconds.
    pub loop_range: Option<(f64, f64)>,
    /// Whether RTX upscaling is wanted; [`Player::rtx_status`] says whether it is happening.
    pub rtx_upscaling: bool,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            file: None,
            position: 0.0,
            duration: 0.0,
            paused: true,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            video_size: None,
            subtitle_delay: 0.0,
            subtitle_scale: 1.0,
            audio_delay: 0.0,
            clear_voices: false,
            fill: false,
            zoom: 1.0,
            aspect: None,
            loop_range: None,
            rtx_upscaling: false,
        }
    }
}

/// Something that happened in the player; drain with [`Player::poll_events`].
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// A file finished loading; duration and tracks are now known.
    FileLoaded,
    /// The file played to its end.
    EndOfFile,
    /// Something went wrong; the text is meant to be shown to the user.
    Error(String),
    /// The list of audio or subtitle tracks changed.
    TracksChanged,
}

/// Why a player call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerError {
    /// `libmpv-2.dll` was not found next to the program.
    LibMpvMissing,
    /// eframe is not running its OpenGL (`glow`) renderer, so video cannot be drawn. Windows does
    /// not need OpenGL.
    NoGlContext,
    /// The file could not be opened.
    OpenFailed(String),
    /// libmpv reported an error.
    Mpv(String),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibMpvMissing => f.write_str("libmpv-2.dll was not found next to the program"),
            Self::NoGlContext => {
                f.write_str("the window is not using the OpenGL renderer, so video cannot be shown")
            }
            Self::OpenFailed(why) => write!(f, "could not open the file: {why}"),
            Self::Mpv(why) => write!(f, "player error: {why}"),
        }
    }
}

impl std::error::Error for PlayerError {}

/// The name of a file without its folder, for naming it in a message.
fn file_name_of(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

/// What to tell the user when libmpv could not play a file, in plain words. `code` is libmpv's
/// error code; the number stays at the end (in brackets) so a bug report can quote it.
/// `technical` is libmpv's own wording, used only for codes with no better text.
fn friendly_play_error(code: c_int, file: Option<&str>, technical: &str) -> String {
    let name = file.map(|name| format!("\"{name}\""));
    let subject = name.clone().unwrap_or_else(|| "The file".to_owned());
    let object = name.unwrap_or_else(|| "the file".to_owned());
    let message = match code {
        mpv::ERROR_LOADING_FAILED => format!(
            "{subject} could not be opened. It may be missing, damaged, or on a drive that is not available."
        ),
        mpv::ERROR_UNKNOWN_FORMAT => format!(
            "{subject} is not a kind of file the player recognises, or the file is damaged."
        ),
        mpv::ERROR_NOTHING_TO_PLAY => format!("{subject} has nothing the player can play."),
        mpv::ERROR_AO_INIT_FAILED => format!(
            "The sound for {object} could not be started. Check that a sound device is available."
        ),
        mpv::ERROR_VO_INIT_FAILED => format!(
            "The picture for {object} could not be started (a problem with the graphics)."
        ),
        mpv::ERROR_UNSUPPORTED | mpv::ERROR_NOT_IMPLEMENTED => {
            format!("{subject} uses something the player does not support.")
        }
        // No better words: libmpv's own, which already end with the code.
        _ => return format!("{subject} could not be played: {technical}."),
    };
    format!("{message} (error {code})")
}

/// The same for a subtitle file that libmpv could not load.
fn friendly_subtitle_error(code: c_int, file: Option<&str>) -> String {
    let subject = file.map_or_else(|| "The subtitle file".to_owned(), |name| format!("\"{name}\""));
    format!(
        "{subject} could not be loaded as subtitles. It may be damaged, or not a kind of subtitle file the player understands. (error {code})"
    )
}

/// What the player knows, kept up to date from libmpv's property-change events.
struct Cache {
    state: PlaybackState,
    /// Decides about RTX upscaling; follows the sizes of the video and the window.
    upscaler: rtx::Upscaler,
    /// Whether the end of the current file has already been reported.
    eof_reported: bool,
    /// While set and in the future, position reports from libmpv are ignored: a seek was just
    /// requested, and they still describe the place we are leaving.
    seek_hold_until: Option<Instant>,
    /// Every track of the loaded file (audio, video and subtitles).
    tracks: Vec<mpv::TrackInfo>,
    /// The chapters of the loaded file, in order.
    chapters: Vec<Chapter>,
    /// The hardware decoder libmpv is using, if any.
    hardware_decoder: Option<String>,
    /// libmpv has said that the processor decodes the picture (not just that it does not know yet).
    software_decoding: bool,
    /// Where in the file libmpv is reading, in bytes.
    stream_pos: Option<u64>,
}

impl Cache {
    fn new() -> Self {
        Self {
            state: PlaybackState::default(),
            upscaler: rtx::Upscaler::default(),
            eof_reported: false,
            seek_hold_until: None,
            tracks: Vec::new(),
            chapters: Vec::new(),
            hardware_decoder: None,
            software_decoding: false,
            stream_pos: None,
        }
    }

    /// Whether this PC is better off with [`LIGHT_DRAWING`]: the graphics card cannot decode the
    /// file, and the picture is full HD or larger. Such a PC has old graphics that share the
    /// computer's memory, and is short of time as well (issue 124). `None` as long as libmpv has not
    /// said both how it decodes and how large the picture is: a slow PC takes a while for that.
    fn wants_light_drawing(&self) -> Option<bool> {
        let (width, height) = self.state.video_size?;
        if !self.software_decoding && self.hardware_decoder.is_none() {
            return None;
        }
        Some(self.software_decoding && (width >= 1920 || height >= 1080))
    }

    /// The tracks of one kind (`"audio"` or `"sub"`), in the file's order.
    fn tracks_of(&self, kind: &str) -> Vec<Track> {
        self.tracks
            .iter()
            .filter(|track| track.kind == kind)
            .map(|track| Track {
                id: track.id,
                title: track.title.clone(),
                lang: track.lang.clone(),
                codec: track.codec.clone(),
                selected: track.selected,
            })
            .collect()
    }

    /// Shows a track choice at once, before libmpv confirms it. `None` marks no track of that kind
    /// as selected (subtitles off); for audio, "automatic" is not applied here because only libmpv
    /// knows which track it picks.
    fn mark_selected(&mut self, kind: &str, id: Option<i64>) {
        for track in self.tracks.iter_mut().filter(|track| track.kind == kind) {
            track.selected = Some(track.id) == id;
        }
    }

    fn seek_holding(&self) -> bool {
        self.seek_hold_until.is_some_and(|until| Instant::now() < until)
    }

    /// Shows the new position at once after a seek request, instead of waiting for libmpv.
    fn note_seek(&mut self, position: f64) {
        self.state.position = position;
        self.seek_hold_until = Some(Instant::now() + SEEK_HOLD);
    }

    /// Stores a changed property. Events worth telling the UI about are added to `out`.
    fn apply_property(&mut self, name: &str, value: mpv::Value, out: &mut Vec<PlayerEvent>) {
        use mpv::Value;
        match (name, value) {
            ("time-pos", Value::Double(v)) => {
                if !self.seek_holding() {
                    self.state.position = v.max(0.0);
                }
            }
            ("time-pos", _) => {
                self.state.position = 0.0;
                self.seek_hold_until = None;
            }
            ("duration", Value::Double(v)) => self.state.duration = v.max(0.0),
            ("duration", _) => self.state.duration = 0.0,
            ("pause", Value::Flag(paused)) => self.state.paused = paused,
            ("volume", Value::Double(v)) => self.state.volume = v.clamp(VOLUME_MIN, VOLUME_MAX),
            ("mute", Value::Flag(muted)) => self.state.muted = muted,
            ("speed", Value::Double(v)) => self.state.speed = v.clamp(SPEED_MIN, SPEED_MAX),
            ("sub-delay", Value::Double(v)) => {
                self.state.subtitle_delay = v.clamp(SUBTITLE_DELAY_MIN, SUBTITLE_DELAY_MAX);
            }
            ("sub-scale", Value::Double(v)) => {
                self.state.subtitle_scale = v.clamp(SUBTITLE_SCALE_MIN, SUBTITLE_SCALE_MAX);
            }
            ("audio-delay", Value::Double(v)) => {
                self.state.audio_delay = v.clamp(AUDIO_DELAY_MIN, AUDIO_DELAY_MAX);
            }
            ("chapter-list", Value::Chapters(chapters)) => self.chapters = chapters,
            ("chapter-list", _) => self.chapters.clear(),
            ("path", Value::Text(path)) => self.state.file = Some(PathBuf::from(path)),
            ("path", _) => self.state.file = None,
            ("video-params", Value::Video(video)) => self.set_video(Some(video)),
            ("video-params", _) => self.set_video(None),
            ("video-out-params/w", Value::Int(width)) => self.upscaler.set_output_width(width),
            ("video-out-params/w", _) => self.upscaler.set_output_width(0),
            ("osd-dimensions", Value::Shown(width, height)) => self.upscaler.set_shown(Some((width, height))),
            ("osd-dimensions", _) => self.upscaler.set_shown(None),
            ("track-list", Value::Tracks(tracks)) => {
                if tracks != self.tracks {
                    self.tracks = tracks;
                    out.push(PlayerEvent::TracksChanged);
                }
            }
            ("track-list", _) => {
                if !self.tracks.is_empty() {
                    self.tracks.clear();
                    out.push(PlayerEvent::TracksChanged);
                }
            }
            // "no" (or nothing) means software decoding.
            ("hwdec-current", Value::Text(name)) => {
                self.software_decoding = name == "no";
                self.hardware_decoder = (!name.is_empty() && name != "no").then_some(name);
            }
            ("hwdec-current", _) => {
                self.software_decoding = false;
                self.hardware_decoder = None;
            }
            ("stream-pos", Value::Int(v)) => self.stream_pos = u64::try_from(v).ok(),
            ("stream-pos", _) => self.stream_pos = None,
            ("eof-reached", Value::Flag(true)) => self.report_end_of_file(out),
            // Seeking back from the end clears the flag: the next end of file is news again.
            ("eof-reached", Value::Flag(false)) => self.eof_reported = false,
            _ => {}
        }
    }

    fn set_video(&mut self, video: Option<rtx::VideoParams>) {
        self.state.video_size = video
            .as_ref()
            .and_then(|video| {
                let width = u32::try_from(video.display_width).ok()?;
                Some((width, u32::try_from(video.display_height).ok()?))
            })
            .filter(|&(width, height)| width > 0 && height > 0);
        self.upscaler.set_video(video);
    }

    /// Reports the end of the file once, however many ways libmpv has of telling us.
    fn report_end_of_file(&mut self, out: &mut Vec<PlayerEvent>) {
        if !self.eof_reported {
            self.eof_reported = true;
            out.push(PlayerEvent::EndOfFile);
        }
    }

    /// Forgets the loaded file.
    fn clear_file(&mut self) {
        self.state.file = None;
        self.state.position = 0.0;
        self.state.duration = 0.0;
        self.state.video_size = None;
        self.state.loop_range = None;
        self.chapters.clear();
        self.seek_hold_until = None;
        self.stream_pos = None;
    }
}

/// The video player. Lives on the UI thread only: it is not `Send`.
pub struct Player {
    // Field order matters: the preview instance owns a whole libmpv of its own and is dropped
    // first; then the video, and with it libmpv's render context, must be dropped before the
    // main libmpv itself.
    thumbs: Option<thumbs::Thumbnailer>,
    /// Draws the video through OpenGL.
    #[cfg(not(windows))]
    video: Option<video::Video>,
    /// The window libmpv draws into.
    #[cfg(windows)]
    child: Option<embed::ChildWindow>,
    /// The libmpv file, as long as libmpv has not been started: see [`Player::for_window`].
    #[cfg(windows)]
    not_started: Option<PathBuf>,
    /// [`USUAL_OUTPUT`] or [`HDR_OUTPUT`], whichever libmpv was last told to use.
    #[cfg(windows)]
    output: &'static str,
    mpv: Option<mpv::Mpv>,
    cache: Cache,
    /// Reads the film ahead of libmpv, for drives that pause.
    ahead: ahead::ReadAhead,
    /// Events produced by calls (such as a command that could not be queued), handed out by the
    /// next `poll_events`.
    pending: Vec<PlayerEvent>,
    /// Used to start the preview instance when the first preview is asked for.
    egui_ctx: Option<egui::Context>,
    /// Starting the preview instance failed once: do not try (and complain) again.
    thumbs_failed: bool,
    /// When a preview was last asked for, to let the file go again after a while.
    thumbs_asked: Option<Instant>,
    /// The preview looked unused in the last check. It is let go only if it still does in the next
    /// frame, so that a pointer resting on the bar (no frames while paused) does not lose it.
    thumbs_idle: bool,
    /// The name (not the folder) of the file last asked for, to name it in an error message.
    last_opened: Option<String>,
    /// The same for the last subtitle file.
    last_subtitle: Option<String>,
    /// When the current file began to play, until it has been judged whether it needs
    /// [`LIGHT_DRAWING`].
    judge_since: Option<Instant>,
    /// Pictures being written: request id and file.
    saving: Vec<(u64, PathBuf)>,
    /// The request id for the next picture.
    next_picture: u64,
    /// The last picture written, until the UI has taken note of it.
    saved_picture: Option<PathBuf>,
    /// Where the answer of a running check for RTX arrives (see [`rtx::check`]).
    #[cfg(windows)]
    rtx_answer: Option<std::sync::mpsc::Receiver<rtx::Finding>>,
    /// The program was in front in the last frame.
    #[cfg(windows)]
    in_front: bool,
    // Raw pointers are neither `Send` nor `Sync`, which pins the player to the UI thread.
    _ui_thread_only: PhantomData<*const ()>,
}

impl Player {
    /// Creates the player for a window of the program (Windows). Call it once, on the window's own
    /// thread; `ctx` is asked to repaint whenever there is news. The player must be dropped before
    /// the window is destroyed.
    ///
    /// libmpv itself is only started by the first [`Player::open`], because it takes several
    /// megabytes of memory even with nothing to play. What was set before that (volume, speed and
    /// so on) counts from the start.
    ///
    /// Fails with [`PlayerError::LibMpvMissing`] if `libmpv-2.dll` is not next to the program. If
    /// the file is there but cannot be used, the first [`Player::open`] says so.
    #[cfg(windows)]
    pub fn for_window(
        ctx: &egui::Context,
        window: &impl raw_window_handle::HasWindowHandle,
    ) -> Result<Self, PlayerError> {
        let dll = mpv::dll_next_to_exe()?;
        if !dll.is_file() {
            return Err(PlayerError::LibMpvMissing);
        }
        let child = embed::ChildWindow::create(window).ok_or_else(|| {
            PlayerError::Mpv("the window for the picture could not be made".to_owned())
        })?;
        let mut player = Self {
            child: Some(child),
            not_started: Some(dll),
            egui_ctx: Some(ctx.clone()),
            ..Self::with_defaults()
        };
        // libmpv starts like this; `state` reads "paused" anyway while nothing is loaded.
        player.cache.state.paused = false;
        Ok(player)
    }

    /// Starts libmpv, if that has not happened yet, and passes on what was set before.
    #[cfg(windows)]
    fn start_engine(&mut self) -> Result<(), PlayerError> {
        let (Some(dll), Some(child), Some(ctx)) = (&self.not_started, &self.child, &self.egui_ctx)
        else {
            return Ok(());
        };
        self.mpv = Some(mpv::Mpv::new_embedded(dll, ctx, child.id())?);
        self.not_started = None;
        self.pass_on_settings();
        Ok(())
    }

    /// Tells a libmpv that was just started what the cache says. What [`Player::open`] sets for
    /// every file is left to it.
    #[cfg(windows)]
    fn pass_on_settings(&mut self) {
        let set = self.cache.state.clone();
        self.set_paused(set.paused);
        self.set_volume(set.volume);
        self.set_muted(set.muted);
        self.set_speed(set.speed);
        self.set_subtitle_delay(set.subtitle_delay);
        self.set_subtitle_scale(set.subtitle_scale);
        self.set_clear_voices(set.clear_voices);
        self.set_fill(set.fill);
    }

    /// Tells libmpv how to draw from now on, if that is news. A film that is still open is drawn anew,
    /// so this is only for [`Player::open`], which replaces it anyway.
    #[cfg(windows)]
    fn choose_output(&mut self, output: &'static str) {
        if self.output != output {
            self.output = output;
            self.send(|mpv| mpv.command_async(0, &["set", "vo", output]));
        }
    }

    /// Creates the player. Call once from eframe's app-creation closure, where the GL context
    /// is current.
    ///
    /// Fails with [`PlayerError::NoGlContext`] if eframe is not using its `glow` renderer, and
    /// with [`PlayerError::LibMpvMissing`] if `libmpv-2.dll` is not next to the program.
    #[cfg(not(windows))]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, PlayerError> {
        if cc.gl.is_none() {
            return Err(PlayerError::NoGlContext);
        }
        let Some(gl_loader) = cc.get_proc_address.clone() else {
            return Err(PlayerError::NoGlContext);
        };
        let mpv = mpv::Mpv::new(&mpv::dll_next_to_exe()?, &cc.egui_ctx)?;
        let render = mpv.create_render_context(gl_loader, cc.egui_ctx.clone())?;
        Ok(Self {
            video: Some(video::Video::new(render)),
            mpv: Some(mpv),
            egui_ctx: Some(cc.egui_ctx.clone()),
            ..Self::with_defaults()
        })
    }

    /// A player with no engine behind it, for unit tests.
    fn with_defaults() -> Self {
        Self {
            thumbs: None,
            egui_ctx: None,
            thumbs_failed: false,
            thumbs_asked: None,
            thumbs_idle: false,
            #[cfg(not(windows))]
            video: None,
            #[cfg(windows)]
            child: None,
            #[cfg(windows)]
            not_started: None,
            #[cfg(windows)]
            output: USUAL_OUTPUT,
            mpv: None,
            cache: Cache::new(),
            ahead: ahead::ReadAhead::default(),
            pending: Vec::new(),
            last_opened: None,
            last_subtitle: None,
            judge_since: None,
            saving: Vec::new(),
            next_picture: FIRST_PICTURE_REQUEST,
            saved_picture: None,
            #[cfg(windows)]
            rtx_answer: None,
            #[cfg(windows)]
            in_front: true,
            _ui_thread_only: PhantomData,
        }
    }

    /// Runs a libmpv call, if there is an engine. A failure is not lost: it is reported as a
    /// [`PlayerEvent::Error`] by the next `poll_events`.
    fn send(&mut self, call: impl FnOnce(&mpv::Mpv) -> Result<(), PlayerError>) {
        let result = self.mpv.as_ref().map(call);
        if let Some(Err(error)) = result {
            self.pending.push(PlayerEvent::Error(error.to_string()));
        }
    }

    /// Switches to [`LIGHT_DRAWING`] for the current file only: libmpv goes back by itself.
    fn draw_lightly(&mut self) {
        for (name, value) in LIGHT_DRAWING {
            let name = format!("file-local-options/{name}");
            self.send(|mpv| mpv.command_async(0, &["set", name.as_str(), value]));
        }
    }

    /// libmpv's own words for an error code, for the messages that have no better text.
    fn mpv_text(&self, code: c_int) -> String {
        match &self.mpv {
            Some(mpv) => mpv.error_text(code),
            None => format!("libmpv error {code}"),
        }
    }

    /// Uses the graphics card's RTX Video Super Resolution (NVIDIA) while the video is shown larger
    /// than it is (`true`), or never (`false`, as at the start). It stays as set until changed.
    ///
    /// This is a wish: a PC without it plays on as usual and no [`PlayerEvent`] follows.
    /// [`Player::rtx_status`] says what is happening. Only Windows has it. While it is active,
    /// [`Player::save_picture`] saves the enlarged picture.
    pub fn set_rtx_upscaling(&mut self, on: bool) {
        self.cache.state.rtx_upscaling = on;
        self.cache.upscaler.set_wanted(on && cfg!(windows));
        self.follow_upscaler();
    }

    /// Whether RTX upscaling is happening, or why not. Cheap: read it on every frame.
    pub fn rtx_status(&self) -> RtxStatus {
        self.cache.upscaler.status()
    }

    /// Does what the upscaler decides, and comes back when it has to be asked again.
    fn follow_upscaler(&mut self) {
        let now = Instant::now();
        #[cfg(windows)]
        if let Some(answer) = &self.rtx_answer {
            use std::sync::mpsc::TryRecvError;
            let finding = match answer.try_recv() {
                Ok(finding) => Some(finding),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(rtx::Finding::Failed),
            };
            if let Some(finding) = finding {
                self.rtx_answer = None;
                self.cache.upscaler.found(finding);
            }
        }
        while let Some(step) = self.cache.upscaler.step(now) {
            match step {
                rtx::Step::Check => self.start_rtx_check(),
                rtx::Step::Apply(factor) => {
                    let filter = rtx::filter(factor);
                    self.send(|mpv| mpv.command_async(RTX_REQUEST, &["vf", "add", filter.as_str()]));
                }
                rtx::Step::Remove => self.remove_rtx_filter(),
            }
        }
        if let (Some(ctx), Some(wait)) = (&self.egui_ctx, self.cache.upscaler.wait(now)) {
            ctx.request_repaint_after(wait);
        }
    }

    fn remove_rtx_filter(&mut self) {
        self.send(|mpv| mpv.command_async(0, &["vf", "remove", rtx::FILTER_LABEL]));
    }

    /// Asks the graphics card on a thread of its own, because that takes a moment.
    #[cfg(windows)]
    fn start_rtx_check(&mut self) {
        let (tell, answer) = std::sync::mpsc::channel();
        let ctx = self.egui_ctx.clone();
        let started = std::thread::Builder::new().name("rtx-check".to_owned()).spawn(move || {
            // Nobody listens any more if the player is gone.
            let _ = tell.send(rtx::check());
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        match started {
            Ok(_) => self.rtx_answer = Some(answer),
            Err(_) => self.cache.upscaler.found(rtx::Finding::Failed),
        }
    }

    #[cfg(not(windows))]
    fn start_rtx_check(&mut self) {
        self.cache.upscaler.found(rtx::Finding::Failed);
    }

    /// Opens a file and starts playing it. Returns as soon as the request is queued; the outcome
    /// arrives as [`PlayerEvent::FileLoaded`] or [`PlayerEvent::Error`].
    pub fn open(&mut self, path: &Path) -> Result<(), PlayerError> {
        #[cfg(windows)]
        {
            self.start_engine()?;
            self.choose_output(if hdr::is_on() { HDR_OUTPUT } else { USUAL_OUTPUT });
        }
        // Before the new file is loaded, because its factor would be wrong for that one.
        if self.cache.upscaler.new_file() {
            self.remove_rtx_filter();
        }
        }
        let Some(mpv) = &self.mpv else {
            return Err(PlayerError::OpenFailed(format!(
                "no player engine is running: {}",
                path.display()
            )));
        };
        // libmpv takes UTF-8 (on Windows it converts to UTF-16 itself).
        let Some(text) = path.to_str() else {
            return Err(PlayerError::OpenFailed(format!(
                "the file name cannot be passed to the player: {}",
                path.display()
            )));
        };
        let result = mpv
            .command_async(OPEN_REQUEST, &["loadfile", text, "replace"])
            .map_err(|error| PlayerError::OpenFailed(error.to_string()));
        if result.is_ok() {
            // Remembered only to name the file if playing it fails later.
            self.last_opened = file_name_of(path);
            // These belong to the old file; libmpv would keep them.
            self.set_loop(None);
            self.set_audio_delay(0.0);
            self.set_zoom(1.0);
            self.set_aspect(None);
        }
        result
    }

    /// Starts or resumes playback.
    pub fn play(&mut self) {
        self.set_paused(false);
    }

    /// Pauses playback.
    pub fn pause(&mut self) {
        self.set_paused(true);
    }

    /// Switches between playing and paused.
    pub fn toggle_pause(&mut self) {
        let paused = self.state().paused;
        self.set_paused(!paused);
    }

    fn set_paused(&mut self, paused: bool) {
        self.cache.state.paused = paused;
        self.send(|mpv| mpv.set_flag("pause", paused));
    }

    /// Stops playback and unloads the file.
    pub fn stop(&mut self) {
        // `paused` is left alone on purpose: libmpv's `pause` property does not change on `stop`,
        // and `state()` already reads `true` while no file is loaded.
        self.set_loop(None);
        self.cache.clear_file();
        self.send(|mpv| mpv.command_async(0, &["stop"]));
    }

    /// Jumps to an absolute position, in seconds.
    pub fn seek_to(&mut self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let target = self.clamp_position(seconds);
        if self.cache.state.file.is_some() {
            self.cache.note_seek(target);
        }
        let text = target.to_string();
        self.send(|mpv| mpv.command_async(0, &["seek", text.as_str(), "absolute"]));
    }

    /// Jumps forward (positive) or back (negative) by some seconds.
    pub fn seek_by(&mut self, delta_seconds: f64) {
        if !delta_seconds.is_finite() {
            return;
        }
        if self.cache.state.file.is_some() {
            let target = self.clamp_position(self.cache.state.position + delta_seconds);
            self.cache.note_seek(target);
        }
        let text = delta_seconds.to_string();
        self.send(|mpv| mpv.command_async(0, &["seek", text.as_str(), "relative"]));
    }

    /// Keeps a position between 0 and the length of the file (when the length is known).
    fn clamp_position(&self, seconds: f64) -> f64 {
        let duration = self.cache.state.duration;
        if duration > 0.0 {
            seconds.clamp(0.0, duration)
        } else {
            seconds.max(0.0)
        }
    }

    /// Sets the volume in percent; clamped to `0.0..=150.0`.
    pub fn set_volume(&mut self, percent: f64) {
        if percent.is_finite() {
            let volume = percent.clamp(VOLUME_MIN, VOLUME_MAX);
            self.cache.state.volume = volume;
            self.send(|mpv| mpv.set_double("volume", volume));
        }
    }

    /// Mutes or unmutes the sound.
    pub fn set_muted(&mut self, muted: bool) {
        self.cache.state.muted = muted;
        self.send(|mpv| mpv.set_flag("mute", muted));
    }

    /// Sets the playback speed; clamped to `0.25..=4.0`.
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() {
            let speed = speed.clamp(SPEED_MIN, SPEED_MAX);
            self.cache.state.speed = speed;
            self.send(|mpv| mpv.set_double("speed", speed));
        }
    }

    /// Shifts the subtitles in time: positive shows them later, negative earlier. In seconds;
    /// clamped to `-60.0..=60.0`. It stays as set until changed (it is not reset by a new file).
    pub fn set_subtitle_delay(&mut self, seconds: f64) {
        if seconds.is_finite() {
            let seconds = seconds.clamp(SUBTITLE_DELAY_MIN, SUBTITLE_DELAY_MAX);
            self.cache.state.subtitle_delay = seconds;
            self.send(|mpv| mpv.set_double("sub-delay", seconds));
        }
    }

    /// Sets the size of subtitle text; `1.0` is normal, clamped to `0.3..=3.0`. It scales text
    /// subtitles, not picture-based ones (DVD or Blu-ray).
    pub fn set_subtitle_scale(&mut self, factor: f64) {
        if factor.is_finite() {
            let factor = factor.clamp(SUBTITLE_SCALE_MIN, SUBTITLE_SCALE_MAX);
            self.cache.state.subtitle_scale = factor;
            self.send(|mpv| mpv.set_double("sub-scale", factor));
        }
    }

    /// Shifts the sound in time, for files where it does not match the picture: positive plays it
    /// later, negative earlier. In seconds; clamped to `-10.0..=10.0`. [`Player::open`] sets it back
    /// to `0.0`.
    pub fn set_audio_delay(&mut self, seconds: f64) {
        if seconds.is_finite() {
            let seconds = seconds.clamp(AUDIO_DELAY_MIN, AUDIO_DELAY_MAX);
            self.cache.state.audio_delay = seconds;
            self.send(|mpv| mpv.set_double("audio-delay", seconds));
        }
    }

    /// Lifts quiet speech and softens loud scenes (`true`), or plays the sound as it is (`false`).
    /// It stays as set until changed, also for the next files. If the sound filter cannot be
    /// started, a [`PlayerEvent::Error`] follows and the state reads `false` again.
    pub fn set_clear_voices(&mut self, on: bool) {
        self.cache.state.clear_voices = on;
        let (request, filter) = if on { (VOICES_REQUEST, CLEAR_VOICES_FILTER) } else { (0, "") };
        self.send(|mpv| mpv.command_async(request, &["af", "set", filter]));
    }

    /// Crops the picture so that it fills the window without black bars (`true`), or shows all of
    /// it (`false`). Bars that are part of the picture itself need [`Player::set_zoom`]. It stays as
    /// set until changed.
    pub fn set_fill(&mut self, fill: bool) {
        self.cache.state.fill = fill;
        self.send(|mpv| mpv.set_double("panscan", if fill { 1.0 } else { 0.0 }));
    }

    /// Zooms into the middle of the picture; `1.0` shows all of it, clamped to `1.0..=3.0`.
    /// [`Player::open`] sets it back to `1.0`.
    pub fn set_zoom(&mut self, factor: f64) {
        if factor.is_finite() {
            let factor = factor.clamp(1.0, ZOOM_MAX);
            self.cache.state.zoom = factor;
            // libmpv wants the power of two.
            self.send(|mpv| mpv.set_double("video-zoom", factor.log2()));
        }
    }

    /// Forces the shape of the picture (width divided by height, such as `16.0 / 9.0`); clamped to
    /// `0.5..=4.0`. `None` goes back to what the file says, and so does [`Player::open`].
    pub fn set_aspect(&mut self, ratio: Option<f64>) {
        if ratio.is_some_and(|ratio| !ratio.is_finite()) {
            return;
        }
        let ratio = ratio.map(|ratio| ratio.clamp(0.5, 4.0));
        self.cache.state.aspect = ratio;
        let value = ratio.map_or_else(|| "no".to_owned(), |ratio| ratio.to_string());
        self.send(|mpv| mpv.command_async(0, &["set", "video-aspect-override", value.as_str()]));
    }

    /// The loaded file's chapters, in order; empty if it has none or nothing is loaded. Cheap: read
    /// it on every frame.
    pub fn chapters(&self) -> &[Chapter] {
        &self.cache.chapters
    }

    /// Repeats the section between two moments (in seconds) until `None` is set, another file is
    /// opened, or playback is stopped. A section whose end is not at least half a second after its
    /// start is ignored. Playback jumps back when it reaches the end of the section; if it
    /// is already past it, nothing happens until the user seeks back.
    pub fn set_loop(&mut self, range: Option<(f64, f64)>) {
        let range = match range {
            None => None,
            Some((a, b)) if a.is_finite() && b.is_finite() => {
                let (start, end) = (self.clamp_position(a), self.clamp_position(b));
                if end - start < LOOP_MIN {
                    return;
                }
                Some((start, end))
            }
            Some(_) => return,
        };
        if range.is_none() && self.cache.state.loop_range.is_none() {
            return;
        }
        self.cache.state.loop_range = range;
        // Off first, so that an old end never meets a new start.
        self.send(|mpv| mpv.command_async(0, &["set", "ab-loop-b", "no"]));
        let (start, end) = match range {
            Some((start, end)) => (start.to_string(), end.to_string()),
            None => ("no".to_owned(), "no".to_owned()),
        };
        self.send(|mpv| mpv.command_async(0, &["set", "ab-loop-a", start.as_str()]));
        self.send(|mpv| mpv.command_async(0, &["set", "ab-loop-b", end.as_str()]));
    }

    /// Saves the current frame, in the video's own size and with the subtitles shown, as a `.png` or
    /// `.jpg` file (the ending of `path` decides). **A file that is already there is replaced.**
    /// While RTX upscaling is active the picture is saved enlarged, as it is shown.
    /// Returns as soon as the request is queued: [`Player::take_saved_picture`] says when the file
    /// is written, and a failure arrives as a [`PlayerEvent::Error`].
    pub fn save_picture(&mut self, path: &Path) -> Result<(), PlayerError> {
        let known = path.extension().and_then(|ending| ending.to_str()).is_some_and(|ending| {
            ["png", "jpg", "jpeg"].iter().any(|known| ending.eq_ignore_ascii_case(known))
        });
        if !known {
            return Err(PlayerError::Mpv("a picture can only be saved as .png or .jpg".to_owned()));
        }
        let Some(mpv) = &self.mpv else {
            return Err(PlayerError::Mpv("no player engine is running".to_owned()));
        };
        let Some(text) = path.to_str() else {
            return Err(PlayerError::Mpv(format!(
                "the file name cannot be passed to the player: {}",
                path.display()
            )));
        };
        let request = self.next_picture;
        mpv.command_async(request, &["screenshot-to-file", text, "subtitles"])?;
        self.next_picture += 1;
        self.saving.push((request, path.to_path_buf()));
        Ok(())
    }

    /// The picture that [`Player::save_picture`] has finished writing, once: the next call gives
    /// `None` until another one is done. Ask after [`Player::poll_events`].
    pub fn take_saved_picture(&mut self) -> Option<PathBuf> {
        self.saved_picture.take()
    }

    /// Takes note of the answer to a picture request.
    fn picture_answered(&mut self, request: u64, error: c_int, out: &mut Vec<PlayerEvent>) {
        let Some(index) = self.saving.iter().position(|(id, _)| *id == request) else {
            return;
        };
        let (_, path) = self.saving.remove(index);
        if error < 0 {
            out.push(PlayerEvent::Error(format!(
                "The picture could not be saved as {}. There may be nothing to save, or the folder may be read-only. (error {error})",
                path.display()
            )));
        } else {
            self.saved_picture = Some(path);
        }
    }

    /// The loaded file's audio tracks, in the file's order. Empty while nothing is loaded.
    /// Refresh your menu when [`PlayerEvent::TracksChanged`] arrives.
    pub fn audio_tracks(&self) -> Vec<Track> {
        self.cache.tracks_of("audio")
    }

    /// The loaded file's subtitle tracks, in the file's order (including ones added with
    /// [`Player::add_subtitle_file`]). Empty while nothing is loaded.
    pub fn subtitle_tracks(&self) -> Vec<Track> {
        self.cache.tracks_of("sub")
    }

    /// Picks an audio track by id; `None` lets the player choose.
    pub fn select_audio(&mut self, id: Option<i64>) {
        if id.is_some() {
            self.cache.mark_selected("audio", id);
        }
        let value = id.map_or_else(|| "auto".to_owned(), |id| id.to_string());
        self.send(|mpv| mpv.command_async(0, &["set", "aid", value.as_str()]));
    }

    /// Picks a subtitle track by id; `None` turns subtitles off.
    pub fn select_subtitle(&mut self, id: Option<i64>) {
        self.cache.mark_selected("sub", id);
        let value = id.map_or_else(|| "no".to_owned(), |id| id.to_string());
        self.send(|mpv| mpv.command_async(0, &["set", "sid", value.as_str()]));
    }

    /// Loads an external subtitle file and shows it. Returns as soon as the request is queued;
    /// if libmpv cannot read the file, a [`PlayerEvent::Error`] follows, and on success a
    /// [`PlayerEvent::TracksChanged`] (the file appears in [`Player::subtitle_tracks`]).
    pub fn add_subtitle_file(&mut self, path: &Path) -> Result<(), PlayerError> {
        let Some(mpv) = &self.mpv else {
            return Err(PlayerError::OpenFailed(format!(
                "no player engine is running: {}",
                path.display()
            )));
        };
        let Some(text) = path.to_str() else {
            return Err(PlayerError::OpenFailed(format!(
                "the file name cannot be passed to the player: {}",
                path.display()
            )));
        };
        let result = mpv
            .command_async(SUBTITLE_REQUEST, &["sub-add", text, "select"])
            .map_err(|error| PlayerError::OpenFailed(error.to_string()));
        if result.is_ok() {
            self.last_subtitle = file_name_of(path);
        }
        result
    }

    /// The hardware decoder libmpv is using for the current video (for example `d3d11va`), or
    /// `None` when it decodes in software or nothing is playing.
    pub fn hardware_decoder(&self) -> Option<String> {
        self.cache.hardware_decoder.clone()
    }

    /// Asks for a small picture of the video at `seconds`, for a seek-bar preview. Call it on every
    /// frame while the pointer is over the seek bar, with the moment under the pointer: it is cheap
    /// and only the newest wish counts. Fetch the result with [`Player::thumbnail`].
    ///
    /// The first call starts a second, silent libmpv, which can take a moment (once). Nothing
    /// happens for files without a picture, or while nothing is loaded.
    pub fn request_thumbnail(&mut self, seconds: f64) {
        if self.mpv.is_none() {
            return;
        }
        let Some(file) = self.cache.state.file.clone() else {
            return;
        };
        let Some((width, height)) = self.cache.state.video_size else {
            return;
        };
        if self.thumbs.is_none() && !self.thumbs_failed {
            match self.start_thumbnailer() {
                Ok(thumbnailer) => self.thumbs = Some(thumbnailer),
                Err(error) => {
                    self.thumbs_failed = true;
                    self.pending.push(PlayerEvent::Error(format!(
                        "Seek-bar previews are not available: {error}"
                    )));
                }
            }
        }
        let aspect = f64::from(width) / f64::from(height.max(1));
        self.thumbs_asked = Some(Instant::now());
        self.thumbs_idle = false;
        if let Some(ctx) = &self.egui_ctx {
            // So that the pictures are let go even if nothing else causes a frame.
            ctx.request_repaint_after(PREVIEW_IDLE + Duration::from_millis(100));
        }
        if let Some(thumbnailer) = &mut self.thumbs {
            // An error here only means there is no preview for this file: not worth a notice.
            let _ = thumbnailer.request(&file, seconds, Some(aspect));
        }
    }

    fn start_thumbnailer(&self) -> Result<thumbs::Thumbnailer, PlayerError> {
        let ctx = self
            .egui_ctx
            .as_ref()
            .ok_or_else(|| PlayerError::Mpv("there is no window to repaint".to_owned()))?;
        thumbs::Thumbnailer::new(&mpv::dll_next_to_exe()?, ctx)
    }

    /// The newest finished preview picture of the loaded file, once [`Player::request_thumbnail`]
    /// has been called and the picture has been drawn; `None` before that, or after another file
    /// was opened.
    pub fn thumbnail(&self) -> Option<&Thumbnail> {
        let thumbnailer = self.thumbs.as_ref()?;
        if thumbnailer.file() != self.cache.state.file.as_deref() {
            return None;
        }
        thumbnailer.current()
    }

    /// A cheap snapshot of the cached values; safe to call every frame.
    ///
    /// It never asks libmpv anything. [`Player::poll_events`] is what refreshes the cache, so
    /// call that first. `paused` reads `true` while no file is loaded.
    pub fn state(&self) -> PlaybackState {
        let mut state = self.cache.state.clone();
        if state.file.is_none() {
            state.paused = true;
        }
        state
    }

    /// Drains what happened since the last call and refreshes the cache. Call once per frame,
    /// before [`Player::state`].
    pub fn poll_events(&mut self) -> Vec<PlayerEvent> {
        let mut out = std::mem::take(&mut self.pending);
        let events: Vec<mpv::Event> = match &self.mpv {
            Some(mpv) => std::iter::from_fn(|| mpv.next_event()).collect(),
            None => Vec::new(),
        };
        for event in events {
            match event {
                mpv::Event::FileLoaded => {
                    self.cache.eof_reported = false;
                    self.cache.seek_hold_until = None;
                    self.judge_since = Some(Instant::now());
                    self.cache.upscaler.file_loaded();
                    out.push(PlayerEvent::FileLoaded);
                }
                // The seek is done: from now on libmpv's positions are the truth again.
                mpv::Event::PlaybackRestart => self.cache.seek_hold_until = None,
                mpv::Event::EndFile { reason, error } => {
                    if reason == mpv::END_FILE_REASON_ERROR {
                        out.push(PlayerEvent::Error(friendly_play_error(
                            error,
                            self.last_opened.as_deref(),
                            &self.mpv_text(error),
                        )));
                    } else if reason == mpv::END_FILE_REASON_EOF {
                        self.cache.report_end_of_file(&mut out);
                    }
                }
                mpv::Event::CommandReply { userdata, error } => {
                    if userdata >= FIRST_PICTURE_REQUEST {
                        self.picture_answered(userdata, error, &mut out);
                    } else if error < 0 {
                        match userdata {
                            OPEN_REQUEST => out.push(PlayerEvent::Error(friendly_play_error(
                                error,
                                self.last_opened.as_deref(),
                                &self.mpv_text(error),
                            ))),
                            SUBTITLE_REQUEST => out.push(PlayerEvent::Error(
                                friendly_subtitle_error(error, self.last_subtitle.as_deref()),
                            )),
                            VOICES_REQUEST => {
                                self.cache.state.clear_voices = false;
                                out.push(PlayerEvent::Error(format!(
                                    "Clear voices could not be switched on. (error {error})"
                                )));
                            }
                            // Playback goes on as usual, and the status says so.
                            RTX_REQUEST => self.cache.upscaler.refused(),
                            _ => {}
                        }
                    }
                }
                mpv::Event::Property { name, value } => {
                    self.cache.apply_property(&name, value, &mut out);
                }
                mpv::Event::Shutdown => {}
            }
        }
        self.ahead.follow(self.cache.state.file.as_deref(), self.cache.stream_pos);
        if self.judge_since.is_some_and(|since| since.elapsed() >= DECODER_SETTLED)
            && let Some(light) = self.cache.wants_light_drawing()
        {
            self.judge_since = None;
            if light {
                self.draw_lightly();
            }
        }
        self.follow_upscaler();
        if let Some(thumbnailer) = &mut self.thumbs {
            thumbnailer.poll();
            // The preview instance must not keep a file open that is no longer the one playing
            // (an open file cannot be deleted or renamed on Windows).
            // It also lets go of the finished pictures when none was asked for in a while.
            let unused = self.thumbs_asked.is_none_or(|at| at.elapsed() >= PREVIEW_IDLE);
            if thumbnailer.file().is_some() {
                let other = thumbnailer.file() != self.cache.state.file.as_deref();
                if other || (unused && self.thumbs_idle) {
                    thumbnailer.release();
                } else if unused {
                    self.thumbs_idle = true;
                    if let Some(ctx) = &self.egui_ctx {
                        ctx.request_repaint();
                    }
                }
            }
        }
        out
    }

    /// Draws the current video frame into `rect`, on a black background. Shows a short message
    /// while no file is loaded.
    pub fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        #[cfg(windows)]
        if let Some(child) = &mut self.child {
            let playing = self.cache.state.file.is_some();
            child.place(ui.ctx(), rect, playing);
        }
        #[cfg(windows)]
        {
            // Back from another program: that may have been the NVIDIA app.
            let in_front = ui.input(|input| input.focused);
            if in_front && !self.in_front {
                self.cache.upscaler.may_have_changed();
                ui.ctx().request_repaint();
            }
            self.in_front = in_front;
        }
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
        #[cfg(not(windows))]
        if let (Some(video), Some(_)) = (&self.video, &self.cache.state.file) {
            return video.paint(painter, rect);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "No video loaded",
            egui::FontId::proportional(16.0),
            egui::Color32::GRAY,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpv::Value;

    #[test]
    fn defaults_mean_nothing_loaded() {
        let s = Player::with_defaults().state();
        assert_eq!(s.file, None);
        assert_eq!(s.duration, 0.0);
        assert!(s.paused);
        assert_eq!((s.volume, s.speed, s.muted), (100.0, 1.0, false));
    }

    #[test]
    fn volume_and_speed_clamp_and_ignore_nonsense() {
        let mut p = Player::with_defaults();
        p.set_volume(500.0);
        assert_eq!(p.state().volume, VOLUME_MAX);
        p.set_volume(-3.0);
        assert_eq!(p.state().volume, VOLUME_MIN);
        p.set_volume(f64::NAN);
        assert_eq!(p.state().volume, VOLUME_MIN);
        p.set_speed(100.0);
        assert_eq!(p.state().speed, SPEED_MAX);
        p.set_speed(0.0);
        assert_eq!(p.state().speed, SPEED_MIN);
        p.set_speed(f64::INFINITY);
        assert_eq!(p.state().speed, SPEED_MIN);
    }

    #[test]
    fn subtitle_delay_and_scale_clamp_ignore_nonsense_and_show_at_once() {
        let mut p = Player::with_defaults();
        assert_eq!((p.state().subtitle_delay, p.state().subtitle_scale), (0.0, 1.0));

        p.set_subtitle_delay(0.5);
        assert_eq!(p.state().subtitle_delay, 0.5);
        p.set_subtitle_delay(-500.0);
        assert_eq!(p.state().subtitle_delay, SUBTITLE_DELAY_MIN);
        p.set_subtitle_delay(500.0);
        assert_eq!(p.state().subtitle_delay, SUBTITLE_DELAY_MAX);
        p.set_subtitle_delay(f64::NAN);
        assert_eq!(p.state().subtitle_delay, SUBTITLE_DELAY_MAX, "nonsense changes nothing");

        p.set_subtitle_scale(1.5);
        assert_eq!(p.state().subtitle_scale, 1.5);
        p.set_subtitle_scale(0.0);
        assert_eq!(p.state().subtitle_scale, SUBTITLE_SCALE_MIN);
        p.set_subtitle_scale(100.0);
        assert_eq!(p.state().subtitle_scale, SUBTITLE_SCALE_MAX);
        p.set_subtitle_scale(f64::INFINITY);
        assert_eq!(p.state().subtitle_scale, SUBTITLE_SCALE_MAX, "nonsense changes nothing");
    }

    #[test]
    fn libmpv_reports_of_subtitle_delay_and_scale_fill_the_cache_clamped() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("sub-delay", Value::Double(-1.25), &mut out);
        cache.apply_property("sub-scale", Value::Double(2.0), &mut out);
        assert_eq!((cache.state.subtitle_delay, cache.state.subtitle_scale), (-1.25, 2.0));
        cache.apply_property("sub-delay", Value::Double(1000.0), &mut out);
        cache.apply_property("sub-scale", Value::Double(0.01), &mut out);
        assert_eq!(cache.state.subtitle_delay, SUBTITLE_DELAY_MAX);
        assert_eq!(cache.state.subtitle_scale, SUBTITLE_SCALE_MIN);
        assert!(out.is_empty(), "these are settings, not events");
    }

    /// What libmpv says about a normal video of this size.
    fn video(width: i64, height: i64) -> Value {
        Value::Video(rtx::VideoParams {
            width,
            height,
            display_width: width,
            display_height: height,
            format: "nv12".to_owned(),
            gamma: "bt.1886".to_owned(),
            ..rtx::VideoParams::default()
        })
    }

    #[test]
    fn only_large_pictures_that_the_processor_decodes_are_drawn_lightly() {
        let judged = |decoder: Value, width, height| {
            let mut cache = Cache::new();
            let mut out = Vec::new();
            cache.apply_property("hwdec-current", decoder, &mut out);
            cache.apply_property("video-params", video(width, height), &mut out);
            cache.wants_light_drawing()
        };
        let text = |name: &str| Value::Text(name.to_owned());
        assert_eq!(judged(text("no"), 3840, 2160), Some(true));
        assert_eq!(judged(text("no"), 1920, 800), Some(true));
        assert_eq!(judged(text("no"), 1080, 1920), Some(true));
        assert_eq!(judged(text("no"), 1280, 720), Some(false), "small ones cost little");
        assert_eq!(judged(text("d3d11va"), 3840, 2160), Some(false), "the graphics card does the work");
        assert_eq!(judged(text(""), 3840, 2160), None, "not known yet");
        assert_eq!(judged(Value::None, 3840, 2160), None, "not known yet");
        assert_eq!(judged(text("no"), 0, 0), None, "the size is not known yet");
    }

    #[test]
    fn a_file_is_judged_only_once_the_size_and_the_decoder_are_known() {
        let long_ago = Instant::now().checked_sub(DECODER_SETTLED * 2).expect("the clock has run for a second");
        let mut p = Player { judge_since: Some(long_ago), ..Player::with_defaults() };
        let mut out = Vec::new();
        p.cache.apply_property("hwdec-current", Value::Text("no".to_owned()), &mut out);
        p.poll_events();
        assert!(p.judge_since.is_some(), "a slow PC has not shown the first picture yet");

        p.cache.apply_property("video-params", video(3840, 2160), &mut out);
        p.poll_events();
        assert!(p.judge_since.is_none(), "judged, and only once");
    }

    #[test]
    fn previews_do_nothing_without_an_engine_or_a_file() {
        let mut p = Player::with_defaults();
        p.request_thumbnail(10.0);
        p.request_thumbnail(f64::NAN);
        assert!(p.thumbnail().is_none());
        assert!(p.poll_events().is_empty(), "and no complaint either");
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_named_and_explained() {
        let text = friendly_play_error(mpv::ERROR_LOADING_FAILED, Some("movie.mkv"), "loading failed");
        assert!(text.starts_with("\"movie.mkv\" could not be opened."), "{text}");
        assert!(text.contains("missing, damaged"), "{text}");
        assert!(text.ends_with("(error -13)"), "{text}");
    }

    #[test]
    fn each_known_error_code_has_its_own_words() {
        let words = |code| friendly_play_error(code, Some("a.mkv"), "technical");
        assert!(words(mpv::ERROR_UNKNOWN_FORMAT).contains("not a kind of file the player recognises"));
        assert!(words(mpv::ERROR_NOTHING_TO_PLAY).contains("has nothing the player can play"));
        assert!(words(mpv::ERROR_AO_INIT_FAILED).contains("sound for \"a.mkv\" could not be started"));
        assert!(words(mpv::ERROR_VO_INIT_FAILED).contains("picture for \"a.mkv\" could not be started"));
        assert!(words(mpv::ERROR_UNSUPPORTED).contains("does not support"));
        assert_eq!(words(mpv::ERROR_UNSUPPORTED).replace("-18", "-19"), words(mpv::ERROR_NOT_IMPLEMENTED));
        for code in [-13, -14, -15, -16, -17, -18, -19] {
            assert!(words(code).ends_with(&format!("(error {code})")));
            assert!(!words(code).contains("technical"), "known codes never show libmpv's wording");
        }
    }

    #[test]
    fn without_a_file_name_the_sentences_still_read_well() {
        let start = friendly_play_error(mpv::ERROR_UNKNOWN_FORMAT, None, "x");
        assert!(start.starts_with("The file is not a kind of file"), "{start}");
        let middle = friendly_play_error(mpv::ERROR_AO_INIT_FAILED, None, "x");
        assert!(middle.starts_with("The sound for the file could not be started"), "{middle}");
    }

    #[test]
    fn an_unknown_error_code_falls_back_to_libmpvs_own_words() {
        let text = friendly_play_error(-20, Some("a.mkv"), "generic error (libmpv error -20)");
        assert_eq!(text, "\"a.mkv\" could not be played: generic error (libmpv error -20).");
    }

    #[test]
    fn a_bad_subtitle_file_is_named_and_explained() {
        let named = friendly_subtitle_error(-13, Some("movie.srt"));
        assert!(named.starts_with("\"movie.srt\" could not be loaded as subtitles."), "{named}");
        assert!(named.ends_with("(error -13)"), "{named}");
        assert!(friendly_subtitle_error(-13, None).starts_with("The subtitle file could not"));
    }

    #[test]
    fn only_the_file_name_is_kept_for_messages() {
        let path = Path::new("films").join("a b.mkv");
        assert_eq!(file_name_of(&path).as_deref(), Some("a b.mkv"));
        assert_eq!(file_name_of(Path::new("")), None);
    }

    #[test]
    fn pause_mute_and_toggle_update_the_cache() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.play();
        assert!(!p.state().paused);
        p.toggle_pause();
        assert!(p.state().paused);
        p.set_muted(true);
        assert!(p.state().muted);
    }

    #[test]
    fn an_idle_player_always_reads_as_paused() {
        let mut p = Player::with_defaults();
        p.play();
        assert!(p.state().paused, "nothing is loaded, so nothing is playing");
    }

    #[test]
    fn seeking_with_no_engine_changes_nothing() {
        let mut p = Player::with_defaults();
        p.seek_to(30.0);
        p.seek_by(-5.0);
        p.seek_by(f64::NAN);
        assert_eq!(p.state().position, 0.0);
        assert!(p.poll_events().is_empty());
    }

    #[test]
    fn a_seek_shows_the_new_position_at_once_and_holds_off_older_reports() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.cache.state.duration = 100.0;
        let mut out = Vec::new();

        p.seek_to(50.0);
        assert_eq!(p.state().position, 50.0);
        // Make the hold long enough that a slow test machine cannot outlast it.
        p.cache.seek_hold_until = Some(Instant::now() + Duration::from_secs(60));
        // libmpv still reports the place we left: ignored while the seek is in flight.
        p.cache.apply_property("time-pos", Value::Double(10.0), &mut out);
        assert_eq!(p.state().position, 50.0);
        // Once libmpv says the seek is done, its reports count again.
        p.cache.seek_hold_until = None;
        p.cache.apply_property("time-pos", Value::Double(51.0), &mut out);
        assert_eq!(p.state().position, 51.0);
    }

    fn sample_tracks() -> Vec<mpv::TrackInfo> {
        let track = |id: i64, kind: &str, lang: &str, selected: bool| mpv::TrackInfo {
            id,
            kind: kind.to_owned(),
            lang: Some(lang.to_owned()),
            title: None,
            codec: Some("codec".to_owned()),
            selected,
        };
        vec![
            track(1, "video", "", true),
            track(1, "audio", "eng", true),
            track(2, "audio", "fra", false),
            track(1, "sub", "eng", false),
        ]
    }

    #[test]
    fn tracks_are_split_by_kind_and_a_change_is_reported_once() {
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        p.cache.apply_property("track-list", Value::Tracks(sample_tracks()), &mut out);
        p.cache.apply_property("track-list", Value::Tracks(sample_tracks()), &mut out);
        assert_eq!(out, vec![PlayerEvent::TracksChanged]);

        let audio = p.audio_tracks();
        assert_eq!(audio.iter().map(|t| (t.id, t.selected)).collect::<Vec<_>>(), [(1, true), (2, false)]);
        assert_eq!(audio[1].lang.as_deref(), Some("fra"));
        assert_eq!(p.subtitle_tracks().len(), 1, "the video track is in neither list");
    }

    #[test]
    fn choosing_a_track_is_shown_at_once() {
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        p.cache.apply_property("track-list", Value::Tracks(sample_tracks()), &mut out);

        p.select_audio(Some(2));
        let audio: Vec<_> = p.audio_tracks().iter().map(|t| t.selected).collect();
        assert_eq!(audio, [false, true]);

        p.select_subtitle(Some(1));
        assert!(p.subtitle_tracks()[0].selected);
        p.select_subtitle(None);
        assert!(!p.subtitle_tracks()[0].selected, "subtitles are off");

        // "Automatic" audio: only libmpv knows which track it will pick, so nothing changes here.
        p.select_audio(None);
        let audio: Vec<_> = p.audio_tracks().iter().map(|t| t.selected).collect();
        assert_eq!(audio, [false, true]);
    }

    #[test]
    fn unloading_clears_the_tracks_and_says_so_only_once() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("track-list", Value::Tracks(sample_tracks()), &mut out);
        cache.apply_property("track-list", Value::None, &mut out);
        cache.apply_property("track-list", Value::None, &mut out);
        assert!(cache.tracks.is_empty());
        assert_eq!(out, vec![PlayerEvent::TracksChanged, PlayerEvent::TracksChanged]);
    }

    #[test]
    fn the_hardware_decoder_reads_none_for_software_decoding() {
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        p.cache.apply_property("hwdec-current", Value::Text("d3d11va".to_owned()), &mut out);
        assert_eq!(p.hardware_decoder().as_deref(), Some("d3d11va"));
        p.cache.apply_property("hwdec-current", Value::Text("no".to_owned()), &mut out);
        assert_eq!(p.hardware_decoder(), None);
        p.cache.apply_property("hwdec-current", Value::Text("d3d11va-copy".to_owned()), &mut out);
        p.cache.apply_property("hwdec-current", Value::Text(String::new()), &mut out);
        assert_eq!(p.hardware_decoder(), None);
        p.cache.apply_property("hwdec-current", Value::Text("dxva2".to_owned()), &mut out);
        p.cache.apply_property("hwdec-current", Value::None, &mut out);
        assert_eq!(p.hardware_decoder(), None);
    }

    #[test]
    fn relative_seeks_stay_inside_the_file() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.cache.state.duration = 100.0;
        p.cache.state.position = 10.0;
        p.seek_by(-20.0);
        assert_eq!(p.state().position, 0.0);
        p.seek_by(500.0);
        assert_eq!(p.state().position, 100.0);
    }

    #[test]
    fn sound_and_picture_settings_clamp_ignore_nonsense_and_show_at_once() {
        let mut p = Player::with_defaults();
        p.set_audio_delay(-0.25);
        assert_eq!(p.state().audio_delay, -0.25);
        p.set_audio_delay(99.0);
        assert_eq!(p.state().audio_delay, AUDIO_DELAY_MAX);
        p.set_audio_delay(f64::NAN);
        assert_eq!(p.state().audio_delay, AUDIO_DELAY_MAX, "nonsense changes nothing");

        p.set_zoom(1.33);
        assert_eq!(p.state().zoom, 1.33);
        p.set_zoom(0.0);
        assert_eq!(p.state().zoom, 1.0);
        p.set_zoom(f64::INFINITY);
        assert_eq!(p.state().zoom, 1.0, "nonsense changes nothing");

        p.set_aspect(Some(100.0));
        assert_eq!(p.state().aspect, Some(4.0));
        p.set_aspect(Some(f64::NAN));
        assert_eq!(p.state().aspect, Some(4.0), "nonsense changes nothing");
        p.set_aspect(None);
        assert_eq!(p.state().aspect, None);

        p.set_fill(true);
        p.set_clear_voices(true);
        assert!(p.state().fill && p.state().clear_voices);
    }

    #[test]
    fn a_section_to_repeat_is_checked_kept_inside_the_file_and_forgotten_on_stop() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.cache.state.duration = 100.0;
        p.set_loop(Some((20.0, 40.0)));
        assert_eq!(p.state().loop_range, Some((20.0, 40.0)));
        p.set_loop(Some((90.0, 500.0)));
        assert_eq!(p.state().loop_range, Some((90.0, 100.0)));
        p.set_loop(Some((10.0, 10.1)));
        p.set_loop(Some((40.0, 20.0)));
        p.set_loop(Some((f64::NAN, 10.0)));
        assert_eq!(p.state().loop_range, Some((90.0, 100.0)), "too short, backwards or nonsense: ignored");
        p.stop();
        assert_eq!(p.state().loop_range, None);
    }

    #[test]
    fn chapters_follow_the_file() {
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        let list = vec![Chapter { title: None, start: 0.0 }, Chapter { title: Some("End".to_owned()), start: 60.0 }];
        p.cache.apply_property("chapter-list", Value::Chapters(list.clone()), &mut out);
        assert_eq!(p.chapters(), list);
        p.cache.apply_property("chapter-list", Value::None, &mut out);
        assert!(p.chapters().is_empty());
    }

    #[test]
    fn a_saved_picture_is_reported_once_and_a_failure_is_an_error() {
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        assert!(p.save_picture(Path::new("a.gif")).is_err_and(|e| e.to_string().contains(".png")));
        p.saving = vec![(1000, PathBuf::from("a.png")), (1001, PathBuf::from("b.png"))];
        p.picture_answered(1001, 0, &mut out);
        assert_eq!(p.take_saved_picture(), Some(PathBuf::from("b.png")));
        assert_eq!(p.take_saved_picture(), None);
        assert!(out.is_empty());
        p.picture_answered(1000, -12, &mut out);
        assert!(matches!(&out[..], [PlayerEvent::Error(text)] if text.contains("could not be saved as a.png")));
        assert!(p.saving.is_empty() && p.take_saved_picture().is_none());
    }

    #[test]
    fn stubs_fail_with_readable_errors() {
        let mut p = Player::with_defaults();
        let err = p.open(Path::new("movie.mkv")).unwrap_err();
        assert!(matches!(err, PlayerError::OpenFailed(_)));
        assert!(err.to_string().contains("movie.mkv"));
        assert!(p.add_subtitle_file(Path::new("movie.srt")).is_err());
        assert!(p.audio_tracks().is_empty() && p.subtitle_tracks().is_empty());
    }

    #[test]
    fn properties_fill_the_cache() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("time-pos", Value::Double(12.5), &mut out);
        cache.apply_property("duration", Value::Double(90.0), &mut out);
        cache.apply_property("pause", Value::Flag(false), &mut out);
        cache.apply_property("volume", Value::Double(250.0), &mut out);
        cache.apply_property("mute", Value::Flag(true), &mut out);
        cache.apply_property("speed", Value::Double(1.5), &mut out);
        cache.apply_property("path", Value::Text("C:\\films\\a.mkv".to_owned()), &mut out);
        let s = &cache.state;
        assert_eq!((s.position, s.duration, s.paused), (12.5, 90.0, false));
        assert_eq!((s.volume, s.muted, s.speed), (VOLUME_MAX, true, 1.5));
        assert_eq!(s.file.as_deref(), Some(Path::new("C:\\films\\a.mkv")));
        assert!(out.is_empty());
    }

    #[test]
    fn unloading_resets_position_duration_and_file() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("path", Value::Text("a.mkv".to_owned()), &mut out);
        cache.apply_property("duration", Value::Double(60.0), &mut out);
        cache.apply_property("time-pos", Value::Double(5.0), &mut out);
        cache.apply_property("path", Value::None, &mut out);
        cache.apply_property("duration", Value::None, &mut out);
        cache.apply_property("time-pos", Value::None, &mut out);
        let s = &cache.state;
        assert_eq!((s.file.clone(), s.position, s.duration), (None, 0.0, 0.0));
    }

    #[test]
    fn video_size_needs_both_sides() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("video-params", video(1920, 0), &mut out);
        assert_eq!(cache.state.video_size, None);
        cache.apply_property("video-params", video(1920, 1080), &mut out);
        assert_eq!(cache.state.video_size, Some((1920, 1080)));
        cache.apply_property("video-params", Value::None, &mut out);
        assert_eq!(cache.state.video_size, None);
    }

    #[test]
    fn rtx_upscaling_is_a_wish_that_outlives_the_file() {
        let mut p = Player::with_defaults();
        assert_eq!((p.state().rtx_upscaling, p.rtx_status()), (false, RtxStatus::Off));
        p.set_rtx_upscaling(true);
        assert!(p.state().rtx_upscaling, "shown at once");
        let idle = if cfg!(windows) { RtxStatus::NotNeeded } else { RtxStatus::Off };
        assert_eq!(p.rtx_status(), idle, "nothing is open");
        p.stop();
        assert!(p.state().rtx_upscaling);
        p.set_rtx_upscaling(false);
        assert_eq!((p.state().rtx_upscaling, p.rtx_status()), (false, RtxStatus::Off));
        assert!(p.poll_events().is_empty(), "never an error message");
    }

    #[test]
    fn enlarged_frames_do_not_change_the_size_of_the_video() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("video-params", video(1280, 720), &mut out);
        cache.apply_property("video-out-params/w", Value::Int(1920), &mut out);
        assert_eq!(cache.state.video_size, Some((1280, 720)));
        assert!(out.is_empty());
    }

    #[test]
    fn stopping_keeps_what_libmpv_said_about_pause() {
        // libmpv keeps `pause` as it was across `stop`, and sends no new `pause` event when the
        // next file starts, so the cache must not invent a `paused = true` of its own.
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        p.cache.apply_property("path", Value::Text("a.mkv".to_owned()), &mut out);
        p.cache.apply_property("pause", Value::Flag(false), &mut out);
        p.stop();
        assert!(p.state().paused, "nothing is loaded, so nothing is playing");
        p.cache.apply_property("path", Value::Text("b.mkv".to_owned()), &mut out);
        assert!(!p.state().paused, "the next file plays, as libmpv last said");
    }

    #[test]
    fn the_end_of_a_file_is_reported_again_after_seeking_back() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.apply_property("eof-reached", Value::Flag(false), &mut out);
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        assert_eq!(out, vec![PlayerEvent::EndOfFile, PlayerEvent::EndOfFile]);
    }

    #[test]
    fn the_end_of_a_file_is_reported_once() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("eof-reached", Value::Flag(false), &mut out);
        assert!(out.is_empty());
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.report_end_of_file(&mut out);
        assert_eq!(out, vec![PlayerEvent::EndOfFile]);
    }

    /// A player as `for_window` makes it, with a hidden window and `dll` as its libmpv.
    #[cfg(windows)]
    fn player_not_started(dll: PathBuf) -> Player {
        let mut p = Player {
            child: Some(embed::ChildWindow::for_tests()),
            not_started: Some(dll),
            egui_ctx: Some(egui::Context::default()),
            ..Player::with_defaults()
        };
        p.cache.state.paused = false;
        p
    }

    #[cfg(windows)]
    #[test]
    fn a_libmpv_that_cannot_start_is_an_error_at_every_open_and_nothing_is_lost() {
        let dll = std::env::temp_dir().join("rust-vp-no-such-folder").join("libmpv-2.dll");
        let mut p = player_not_started(dll);
        p.set_volume(35.0);
        for _ in 0..2 {
            assert!(matches!(p.open(Path::new("movie.mkv")), Err(PlayerError::LibMpvMissing)));
            assert!(p.mpv.is_none() && p.poll_events().is_empty());
        }
        assert_eq!(p.state().volume, 35.0);
    }

    /// Needs the real libmpv and a film (any with a picture and at least 5 s): `RUST_VP_TEST_LIBMPV`
    /// and `RUST_VP_TEST_FILM`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs libmpv and a test film; see the comment"]
    fn the_real_libmpv_starts_with_the_first_file_and_hears_what_was_set_before() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let film = PathBuf::from(std::env::var_os("RUST_VP_TEST_FILM").expect("RUST_VP_TEST_FILM is set"));
        let mut p = player_not_started(dll.into());
        p.set_volume(35.0);
        p.set_muted(true);
        p.set_speed(1.5);
        p.set_subtitle_delay(1.5);
        p.set_subtitle_scale(1.2);
        p.set_clear_voices(true);
        p.set_fill(true);
        assert!(p.poll_events().is_empty() && p.mpv.is_none(), "nothing runs before a file is opened");
        assert!(p.state().paused, "nothing is loaded, so nothing is playing");

        p.open(&film).expect("libmpv starts");
        let end = Instant::now() + Duration::from_secs(20);
        while p.state().position < 1.0 {
            assert!(Instant::now() < end, "timed out: {:?}", p.state());
            for event in p.poll_events() {
                assert!(!matches!(event, PlayerEvent::Error(_)), "{event:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // By now libmpv has reported each of these itself, so this is what it uses.
        let s = p.state();
        assert_eq!((s.volume, s.muted, s.speed, s.paused), (35.0, true, 1.5, false));
        // (libmpv keeps the scale in single precision.)
        assert!(s.subtitle_delay == 1.5 && (s.subtitle_scale - 1.2).abs() < 1e-6);
        assert!(s.clear_voices && s.fill);
        // The next file does not start a second one.
        p.open(&film).expect("queued");
        assert!(p.not_started.is_none());
    }

    /// Needs the real libmpv and a film (best one in HDR10): `RUST_VP_TEST_LIBMPV` and
    /// `RUST_VP_TEST_FILM`. No HDR screen is needed: it does not check what a screen shows.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs libmpv and a test film; see the comment"]
    fn the_real_libmpv_changes_to_the_hdr_output_and_back_and_saves_pictures_in_both() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let film = PathBuf::from(std::env::var_os("RUST_VP_TEST_FILM").expect("RUST_VP_TEST_FILM is set"));
        let dir = std::env::temp_dir().join(format!("rust-vp-hdr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let log = dir.join("log.txt");
        let mut p = player_not_started(dll.into());
        p.open(&film).expect("libmpv starts");
        let log_name = log.to_str().expect("a plain path");
        p.send(|mpv| mpv.command_async(0, &["set", "log-file", log_name]));
        let wait = |p: &mut Player, what: &str, done: &mut dyn FnMut(&mut Player) -> bool| {
            let end = Instant::now() + Duration::from_secs(20);
            while !done(p) {
                assert!(Instant::now() < end, "timed out: {what}; {:?}", p.state());
                for event in p.poll_events() {
                    assert!(!matches!(event, PlayerEvent::Error(_)), "{what}: {event:?}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut p, "play", &mut |p| p.state().position > 0.5);
        for (output, name) in [(HDR_OUTPUT, "hdr"), (USUAL_OUTPUT, "usual")] {
            p.choose_output(output);
            let from = p.state().position;
            wait(&mut p, "play on", &mut |p| p.state().position > from + 0.5);
            let picture = dir.join(format!("{name}.png"));
            p.save_picture(&picture).expect("queued");
            wait(&mut p, "picture", &mut |p| p.take_saved_picture().is_some());
            assert!(std::fs::metadata(&picture).expect("the picture is there").len() > 500);
        }
        drop(p);
        let said = std::fs::read_to_string(&log).expect("the log");
        assert!(said.contains("VO: [gpu-next]") && said.contains("VO: [gpu]"), "see {}", log.display());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A player on the real libmpv, without a window: the picture goes nowhere until a render
    /// context draws it, and the sound goes to `sound` as raw samples.
    fn real_player(sound: &Path) -> (mpv::RenderContext, Player) {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let sound = sound.to_str().expect("a plain path");
        let extra = [("ao", "pcm"), ("ao-pcm-file", sound), ("ao-pcm-waveheader", "no")];
        let mpv = mpv::Mpv::new_for_tests(Path::new(&dll), &extra).expect("libmpv starts");
        let render = mpv.create_sw_render_context(egui::Context::default()).expect("a render context");
        (render, Player { mpv: Some(mpv), ..Player::with_defaults() })
    }

    /// Runs the player until `done` says so; every error it reports fails the test.
    fn run_until(render: &mpv::RenderContext, p: &mut Player, what: &str, mut done: impl FnMut(&mut Player, &[PlayerEvent]) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if render.frame_ready() {
                render.take_frame();
            }
            let events = p.poll_events();
            assert!(!events.iter().any(|e| matches!(e, PlayerEvent::Error(_))), "{what}: {events:?}");
            if done(p, &events) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out: {what}; {:?}", p.state());
    }

    fn picture(render: &mpv::RenderContext) -> Vec<u32> {
        let mut pixels = vec![0u32; 320 * 320];
        assert!(render.render_sw(320, 320, &mut pixels));
        pixels
    }

    /// How many rows of a 320 x 320 drawing are not black in the middle.
    fn lit_rows(pixels: &[u32]) -> usize {
        (0..320).filter(|row| pixels[row * 320 + 160] & 0x00ff_ffff != 0).count()
    }

    /// Plays `RUST_VP_TEST_FILM` for 20 s and prints when it stood still, to try it with a drive that
    /// is made to pause. `RUST_VP_TEST_NO_AHEAD` leaves the reading ahead out.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "a measurement; needs libmpv and a test film"]
    fn the_real_libmpv_plays_on_while_the_drive_pauses() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let film = PathBuf::from(std::env::var_os("RUST_VP_TEST_FILM").expect("RUST_VP_TEST_FILM is set"));
        let without = std::env::var_os("RUST_VP_TEST_NO_AHEAD").is_some();
        let extra = [("vo", "null"), ("ao", "null"), ("hwdec", "no")];
        let mut p = Player::with_defaults();
        p.mpv = Some(mpv::Mpv::new_for_tests(Path::new(&dll), &extra).expect("libmpv starts"));
        p.open(&film).expect("queued");
        let started = Instant::now();
        let (mut last, mut since, mut freezes) = (0.0, Instant::now(), Vec::new());
        while started.elapsed() < Duration::from_secs(20) {
            p.poll_events();
            if without {
                p.ahead = ahead::ReadAhead::default();
            }
            let now = p.state().position;
            if now != last {
                if last > 0.0 && since.elapsed() > Duration::from_millis(250) {
                    freezes.push(since.elapsed().as_secs_f64());
                }
                (last, since) = (now, Instant::now());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").expect("Linux");
        let memory = rollup.lines().find(|line| line.starts_with("Private_Dirty")).unwrap_or_default();
        println!("at {last:.1} s, froze {freezes:.2?}, {memory}, told {:?}", p.ahead);
        assert!(last > 5.0, "it played");
    }

    /// Needs the real libmpv and a test film: `RUST_VP_TEST_LIBMPV` and `RUST_VP_TEST_FILM` (16:9, at
    /// least 20 s, light all over, chapters at 0, 5 and 10 s, the second one called `Two`).
    #[test]
    #[ignore = "needs libmpv and a test film; see the comment"]
    fn the_real_libmpv_does_chapters_loops_pictures_and_shapes() {
        let film = PathBuf::from(std::env::var_os("RUST_VP_TEST_FILM").expect("RUST_VP_TEST_FILM is set"));
        let dir = std::env::temp_dir().join(format!("rust-vp-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let (render, mut p) = real_player(&dir.join("sound.raw"));
        p.open(&film).expect("queued");
        run_until(&render, &mut p, "load", |p, _| p.chapters().len() == 3 && p.state().video_size.is_some());
        assert_eq!(p.chapters()[1], Chapter { title: Some("Two".to_owned()), start: 5.0 });

        // Settings that libmpv must accept while playing.
        p.set_clear_voices(true);
        p.set_audio_delay(0.5);
        run_until(&render, &mut p, "play on", |p, _| p.state().position > 0.5);
        assert!(p.state().clear_voices && p.state().audio_delay == 0.5);

        // Repeat: goes back at the end of the section, more than once, never past it.
        p.set_loop(Some((2.0, 3.0)));
        let (mut last, mut jumps) = (0.0, 0);
        run_until(&render, &mut p, "loop", |p, _| {
            let now = p.state().position;
            assert!(now < 3.3, "ran past the section: {now}");
            if now < last - 0.5 {
                jumps += 1;
            }
            last = now;
            jumps == 2
        });
        p.set_loop(None);
        run_until(&render, &mut p, "loop off", |p, _| p.state().position > 3.5);

        // A section that ends with the file repeats too, and the file does not count as finished.
        p.set_loop(Some((p.state().duration - 1.0, p.state().duration)));
        p.seek_to(p.state().duration - 0.8);
        (last, jumps) = (0.0, 0);
        run_until(&render, &mut p, "loop at the end", |p, events| {
            assert!(!events.contains(&PlayerEvent::EndOfFile), "the section ended the file");
            let now = p.state().position;
            if now < last - 0.5 {
                jumps += 1;
            }
            last = now;
            jumps == 2
        });
        p.set_loop(None);
        p.pause();

        // Pictures: a name with characters that libmpv's own command language would expand.
        for name in ["a ${path} \u{e9}.png", "b.JPG"] {
            let file = dir.join(name);
            p.save_picture(&file).expect("queued");
            let mut saved = None;
            run_until(&render, &mut p, "picture", |p, _| {
                saved = p.take_saved_picture();
                saved.is_some()
            });
            assert_eq!(saved.as_deref(), Some(file.as_path()));
            assert!(std::fs::metadata(&file).expect("the picture is there").len() > 500);
        }
        p.save_picture(&dir.join("no-such-folder").join("c.png")).expect("queued");
        let end = Instant::now() + Duration::from_secs(10);
        let mut failed = false;
        while !failed && Instant::now() < end {
            failed = p.poll_events().iter().any(|e| matches!(e, PlayerEvent::Error(t) if t.contains("could not be saved")));
        }
        assert!(failed, "a folder that is not there is reported");

        // Shapes, drawn into a square: 16:9 leaves bars, filling removes them.
        let settle = |p: &mut Player, what: &str, want: std::ops::RangeInclusive<usize>| {
            run_until(&render, p, what, |_, _| want.contains(&lit_rows(&picture(&render))));
        };
        settle(&mut p, "bars", 170..=190);
        p.set_fill(true);
        settle(&mut p, "fill", 320..=320);
        p.set_fill(false);
        settle(&mut p, "fill off", 170..=190);
        p.set_zoom(1.5);
        settle(&mut p, "zoom", 260..=280);
        p.set_zoom(1.0);
        p.set_aspect(Some(4.0 / 3.0));
        settle(&mut p, "4:3", 230..=250);
        p.set_aspect(None);
        settle(&mut p, "own shape", 170..=190);

        // Another file does not inherit the section or what was set for the old one.
        p.set_loop(Some((2.0, 3.0)));
        p.set_zoom(1.5);
        p.set_aspect(Some(4.0 / 3.0));
        p.open(&film).expect("queued");
        p.play();
        assert_eq!(p.state().loop_range, None);
        assert_eq!((p.state().audio_delay, p.state().zoom, p.state().aspect), (0.0, 1.0, None));
        assert!(p.state().clear_voices, "this one is for every file");
        run_until(&render, &mut p, "no old loop", |p, _| (3.5..6.0).contains(&p.state().position));
        settle(&mut p, "no old shape", 170..=190);
        assert_eq!(p.state().audio_delay, 0.0, "libmpv agrees");
        drop(render);
        drop(p);
        std::fs::remove_dir_all(&dir).expect("tidy up");
    }
}
