//! Seek-bar previews: small pictures of other moments of the file you are watching.
//!
//! The playing video cannot be used for this without disturbing it, so a second, silent libmpv
//! is started the first time you hover the seek bar. It never plays: it jumps to the moment asked
//! for (to the nearest key frame, which is fast and at most a second or two off), draws one small
//! frame into memory with libmpv's software renderer, and hands the picture over.
//!
//! Decoding a film takes a lot of memory, most of it for frames that a preview never shows: over
//! 250 MB for some 4K films. So libmpv gets only the one key frame where that is possible (see
//! `keyframe.rs`), and lets go of everything as soon as the picture is drawn.
//!
//! Only one picture is ever being made, and only the newest wish counts, so fast mouse movement
//! cannot build up a backlog. Finished pictures are kept (a small cache), so moving back over the
//! same places is instant. Everything happens on the UI thread, without waiting: libmpv's answers
//! are read in [`Thumbnailer::poll`], which the player calls from `poll_events`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::keyframe::film_of_key_frame;
use crate::mpv::{self, Event, FilmMaker, Mpv, RenderContext};
use crate::{PlayerError, Thumbnail};

/// How many finished pictures are kept.
const CACHE_SIZE: usize = 48;
/// Moments closer together than this (in seconds) share one picture.
const BUCKET_SECONDS: f64 = 1.0;
/// Height of every preview, in pixels.
const HEIGHT: i32 = 90;
/// Narrowest and widest preview, in pixels.
const MIN_WIDTH: i32 = 96;
const MAX_WIDTH: i32 = 256;
/// If libmpv has said the jump is done but never flags a new frame, draw after this long anyway.
const FRAME_PATIENCE: Duration = Duration::from_millis(250);
/// After this many key frames in a row that could not be used, the film is taken to have none that
/// can be cut out.
const MOST_MISSES: u8 = 3;

/// The width of a preview for a video with this width-to-height ratio. A multiple of 16, so that
/// each row of pixels is a multiple of 64 bytes (what libmpv draws fastest), between 96 and 256.
pub(crate) fn width_for(aspect: f64) -> i32 {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        16.0 / 9.0
    };
    let sixteenths = (f64::from(HEIGHT) * aspect / 16.0).round() as i32;
    (sixteenths * 16).clamp(MIN_WIDTH, MAX_WIDTH)
}

/// Which picture a moment belongs to.
pub(crate) fn bucket_of(seconds: f64) -> i64 {
    (seconds.max(0.0) / BUCKET_SECONDS).round() as i64
}

/// libmpv's `rgb0` pixels (in memory: red, green, blue, one unused byte) as RGBA bytes, row by
/// row from the top, fully opaque.
pub(crate) fn rgba_from_rgb0(pixels: &[u32]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for pixel in pixels {
        let [red, green, blue, _] = pixel.to_ne_bytes();
        rgba.extend_from_slice(&[red, green, blue, 255]);
    }
    rgba
}

/// The most recently drawn pictures, oldest first; the oldest is dropped when it is full.
#[derive(Default)]
pub(crate) struct PreviewCache {
    entries: VecDeque<(i64, Thumbnail)>,
}

impl PreviewCache {
    pub(crate) fn get(&self, bucket: i64) -> Option<&Thumbnail> {
        self.entries
            .iter()
            .find(|(entry, _)| *entry == bucket)
            .map(|(_, thumbnail)| thumbnail)
    }

    pub(crate) fn insert(&mut self, bucket: i64, thumbnail: Thumbnail) {
        self.entries.retain(|(entry, _)| *entry != bucket);
        self.entries.push_back((bucket, thumbnail));
        while self.entries.len() > CACHE_SIZE {
            self.entries.pop_front();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The key frames of films, as addresses that libmpv can open.
struct KeyFrames;

impl KeyFrames {
    /// The address of the key frame that a jump to `seconds` in `film` lands on.
    fn address(film: &str, seconds: f64) -> String {
        format!("{}://{seconds}/{film}", Self::PROTOCOL)
    }

    /// The opposite of [`KeyFrames::address`].
    fn parts(address: &str) -> Option<(f64, &Path)> {
        let rest = address.strip_prefix(Self::PROTOCOL)?.strip_prefix("://")?;
        let (seconds, film) = rest.split_once('/')?;
        Some((seconds.parse().ok()?, Path::new(film)))
    }
}

impl FilmMaker for KeyFrames {
    const PROTOCOL: &'static str = "rust-vp-key-frame";

    fn film(address: &str) -> Option<Vec<u8>> {
        let (seconds, film) = Self::parts(address)?;
        film_of_key_frame(film, seconds)
    }
}

/// How the current film is given to libmpv.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Only the key frame that is needed.
    KeyFrame,
    /// The whole film, because its key frames cannot be cut out.
    WholeFilm,
    /// Not at all: libmpv cannot open it either.
    None,
}

impl Way {
    /// How to make the next picture after one was made in this way. A single key frame that could not
    /// be used says little about the others, and the whole film takes over 200 MB for each picture of
    /// some 4K films: so go back to key frames, unless too many (`misses`) have failed.
    fn after_success(self, misses: u8) -> Self {
        if self == Self::WholeFilm && misses < MOST_MISSES { Self::KeyFrame } else { self }
    }
}

/// The second libmpv and what it is doing.
pub(crate) struct Thumbnailer {
    // Field order matters: the render context must be dropped before its libmpv instance.
    render: RenderContext,
    mpv: Mpv,
    /// The file the previews are of, if any. libmpv has it open only while it makes a picture.
    file: Option<PathBuf>,
    way: Way,
    /// How many key frames in a row could not be used.
    misses: u8,
    /// Counts the times libmpv was told to load something; also names the newest of them.
    loads: u64,
    /// libmpv has begun with the newest load. Until then, what it reports is about an older one,
    /// possibly of another film.
    load_begun: bool,
    /// When libmpv was told to let go of what it has open, if it has not done so yet.
    stopping: Option<Instant>,
    /// libmpv has finished loading what the current picture is made from.
    file_loaded: bool,
    /// libmpv has said that it has got to the picture.
    restarted: bool,
    /// When it said so.
    restarted_at: Option<Instant>,
    /// libmpv has closed again what the current picture is made from.
    ended: bool,
    /// A frame has been taken from libmpv since the current picture was started.
    frame_taken: bool,
    /// The moment being drawn now, if a picture is under way.
    in_flight: Option<f64>,
    /// The newest moment asked for that has not been started yet.
    wanted: Option<f64>,
    /// Width and height of the pictures drawn for the current file.
    size: (i32, i32),
    cache: PreviewCache,
    /// The newest picture, for the caller to show.
    current: Option<Thumbnail>,
}

impl Thumbnailer {
    /// Starts the second instance. It is lightweight until a file is loaded into it.
    pub(crate) fn new(dll: &Path, repaint: &egui::Context) -> Result<Self, PlayerError> {
        let mpv = Mpv::new_for_thumbnails(dll, repaint)?;
        mpv.serve_films::<KeyFrames>()?;
        let render = mpv.create_sw_render_context(repaint.clone())?;
        Ok(Self {
            render,
            mpv,
            file: None,
            way: Way::KeyFrame,
            misses: 0,
            loads: 0,
            load_begun: false,
            stopping: None,
            file_loaded: false,
            restarted: false,
            restarted_at: None,
            ended: false,
            frame_taken: false,
            in_flight: None,
            wanted: None,
            size: (width_for(16.0 / 9.0), HEIGHT),
            cache: PreviewCache::default(),
            current: None,
        })
    }

    /// The file the previews are of, if any.
    pub(crate) fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The newest finished picture.
    pub(crate) fn current(&self) -> Option<&Thumbnail> {
        self.current.as_ref()
    }

    /// Asks for a preview of `seconds` into `file`. Cheap: call it on every frame of a hover.
    /// `aspect` is the video's width divided by its height, if known.
    pub(crate) fn request(
        &mut self,
        file: &Path,
        seconds: f64,
        aspect: Option<f64>,
    ) -> Result<(), PlayerError> {
        if !seconds.is_finite() {
            return Ok(());
        }
        let seconds = seconds.max(0.0);
        if self.file.as_deref() != Some(file) {
            if file.to_str().is_none() {
                return Err(PlayerError::OpenFailed(
                    "the file name cannot be passed to the player".to_owned(),
                ));
            }
            self.forget();
            self.file = Some(file.to_path_buf());
            self.size = (width_for(aspect.unwrap_or(16.0 / 9.0)), HEIGHT);
        }
        if let Some(hit) = self.cache.get(bucket_of(seconds)) {
            self.current = Some(hit.clone());
            self.wanted = None;
            return Ok(());
        }
        self.wanted = Some(seconds);
        self.advance();
        Ok(())
    }

    /// Lets go of the file and drops its pictures.
    pub(crate) fn release(&mut self) {
        self.forget();
        self.stop();
    }

    /// Lets libmpv close what it has open, and with it free the memory for decoding.
    fn stop(&self) {
        // Ignored on purpose: if the instance cannot be told to stop, it only keeps the file open.
        let _ = self.mpv.command_async(0, &["stop"]);
    }

    /// Clears everything that belongs to the current file.
    fn forget(&mut self) {
        self.file = None;
        self.way = Way::KeyFrame;
        self.misses = 0;
        self.in_flight = None;
        self.wanted = None;
        self.cache.clear();
        self.current = None;
    }

    /// Reads what libmpv has to say, draws the picture if it is ready, and starts the next one if
    /// one is wanted. Never waits.
    pub(crate) fn poll(&mut self) {
        // First of all, and even before the picture is reported as ready: libmpv holds that back
        // until the new frame has been taken.
        if self.render.frame_ready() {
            self.render.take_frame();
            self.frame_taken = true;
        }
        while let Some(event) = self.mpv.next_event() {
            match event {
                Event::CommandReply { userdata, error } if userdata == self.loads => {
                    self.load_begun = true;
                    self.frame_taken = false;
                    if error < 0 {
                        self.next_way();
                    }
                }
                _ if !self.load_begun => {}
                Event::FileLoaded => self.file_loaded = true,
                Event::PlaybackRestart => {
                    self.restarted = true;
                    self.restarted_at = Some(Instant::now());
                }
                Event::EndFile { reason, .. } => {
                    self.ended = true;
                    self.stopping = None;
                    if reason == mpv::END_FILE_REASON_ERROR {
                        self.next_way();
                    }
                }
                _ => {}
            }
        }
        if let Some(seconds) = self.in_flight
            && self.file_loaded
            && self.restarted
        {
            let patient = self.restarted_at.is_some_and(|at| at.elapsed() > FRAME_PATIENCE);
            if self.frame_taken || self.render.frame_ready() || (patient && self.way != Way::KeyFrame) {
                self.draw(seconds);
                self.stop();
                self.in_flight = None;
                if self.way == Way::KeyFrame {
                    self.misses = 0;
                }
                self.way = self.way.after_success(self.misses);
                if !self.ended {
                    self.stopping = Some(Instant::now());
                }
            } else if patient {
                // The key frame alone was not enough for the decoder.
                self.next_way();
            }
        }
        self.advance();
    }

    /// libmpv could not make the picture under way: tries it another way, if there is one.
    fn next_way(&mut self) {
        let Some(seconds) = self.in_flight.take() else {
            return;
        };
        self.way = match self.way {
            Way::KeyFrame => {
                self.misses = self.misses.saturating_add(1);
                Way::WholeFilm
            }
            // This file cannot be previewed: give up on it quietly. The main player reports real
            // playback problems itself.
            Way::WholeFilm | Way::None => Way::None,
        };
        // Unless the mouse is somewhere else by now.
        self.wanted.get_or_insert(seconds);
    }

    /// Starts the next picture, if the instance is free and a moment is wanted.
    fn advance(&mut self) {
        // The next picture has to wait until the memory of the last one is free again.
        let stopping = self.stopping.is_some_and(|since| since.elapsed() < FRAME_PATIENCE);
        if self.in_flight.is_some() || stopping {
            return;
        }
        let (Some(seconds), Some(file)) =
            (self.wanted.take(), self.file.as_deref().and_then(Path::to_str))
        else {
            return;
        };
        self.loads += 1;
        let started = match self.way {
            Way::KeyFrame => {
                let address = KeyFrames::address(file, seconds);
                self.mpv.command_async(self.loads, &["loadfile", address.as_str()])
            }
            Way::WholeFilm => {
                let start = format!("start={seconds}");
                self.mpv.command_async(self.loads, &["loadfile", file, "replace", "-1", start.as_str()])
            }
            Way::None => return,
        };
        if started.is_ok() {
            self.in_flight = Some(seconds);
            self.load_begun = false;
            self.stopping = None;
            self.ended = false;
            self.file_loaded = false;
            self.restarted = false;
            self.restarted_at = None;
            self.frame_taken = false;
        }
    }

    /// Draws the frame libmpv is showing into a picture for `seconds`.
    fn draw(&mut self, seconds: f64) {
        let (width, height) = self.size;
        let (Ok(columns), Ok(rows)) = (u32::try_from(width), u32::try_from(height)) else {
            return;
        };
        let mut pixels = vec![0_u32; columns as usize * rows as usize];
        if !self.render.render_sw(width, height, &mut pixels) {
            return;
        }
        let thumbnail = Thumbnail {
            time: seconds,
            width: columns,
            height: rows,
            rgba: rgba_from_rgb0(&pixels),
        };
        self.cache.insert(bucket_of(seconds), thumbnail.clone());
        self.current = Some(thumbnail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(time: f64) -> Thumbnail {
        Thumbnail {
            time,
            width: 2,
            height: 1,
            rgba: vec![0; 8],
        }
    }

    #[test]
    fn the_width_follows_the_proportions_in_steps_of_sixteen() {
        assert_eq!(width_for(16.0 / 9.0), 160);
        assert_eq!(width_for(4.0 / 3.0), 128);
        assert_eq!(width_for(2.39), 208, "90 x 2.39 is 215, nearest 16 is 208");
        for aspect in [0.5, 1.0, 1.33, 1.78, 2.4, 3.0, 10.0] {
            let width = width_for(aspect);
            assert_eq!(width % 16, 0, "{aspect}: {width}");
            assert!((MIN_WIDTH..=MAX_WIDTH).contains(&width), "{aspect}: {width}");
        }
    }

    #[test]
    fn a_missing_or_silly_proportion_means_sixteen_by_nine() {
        for aspect in [f64::NAN, f64::INFINITY, 0.0, -2.0] {
            assert_eq!(width_for(aspect), 160);
        }
    }

    #[test]
    fn moments_within_a_second_share_a_picture() {
        assert_eq!(bucket_of(10.2), bucket_of(9.8));
        assert_ne!(bucket_of(10.0), bucket_of(12.0));
        assert_eq!(bucket_of(-5.0), 0);
        assert_eq!(bucket_of(0.4), 0);
    }

    #[test]
    fn the_address_of_a_key_frame_can_be_taken_apart_again() {
        for film in ["C:\\films\\a film.mkv", "/films/a//b.mkv", "\\\\server\\share\\100% é.mkv"] {
            let address = KeyFrames::address(film, 1234.5678);
            assert_eq!(KeyFrames::parts(&address), Some((1234.5678, Path::new(film))));
        }
        for wrong in ["", "rust-vp-key-frame://", "rust-vp-key-frame://x/a.mkv", "file://1/a.mkv"] {
            assert_eq!(KeyFrames::parts(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn one_key_frame_that_fails_does_not_mean_the_whole_film_from_then_on() {
        assert!(Way::WholeFilm.after_success(1) == Way::KeyFrame);
        assert!(Way::WholeFilm.after_success(MOST_MISSES) == Way::WholeFilm, "it has none that can be used");
        assert!(Way::KeyFrame.after_success(0) == Way::KeyFrame);
        assert!(Way::None.after_success(1) == Way::None);
    }

    #[test]
    fn libmpvs_pixel_bytes_become_opaque_rgba() {
        // In memory: red = 10, green = 20, blue = 30, and a garbage byte (here 99).
        let pixel = u32::from_ne_bytes([10, 20, 30, 99]);
        assert_eq!(rgba_from_rgb0(&[pixel, pixel]), vec![10, 20, 30, 255, 10, 20, 30, 255]);
        assert!(rgba_from_rgb0(&[]).is_empty());
    }

    #[test]
    fn the_cache_keeps_the_newest_pictures_and_replaces_a_repeat() {
        let mut cache = PreviewCache::default();
        for second in 0..(CACHE_SIZE as i64 + 10) {
            cache.insert(second, picture(second as f64));
        }
        assert_eq!(cache.len(), CACHE_SIZE);
        assert!(cache.get(0).is_none(), "the oldest were dropped");
        assert!(cache.get(CACHE_SIZE as i64 + 9).is_some());

        cache.insert(30, picture(30.5));
        assert_eq!(cache.len(), CACHE_SIZE, "a repeat replaces, it does not add");
        assert_eq!(cache.get(30).map(|t| t.time), Some(30.5));

        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    /// Needs the real libmpv and a film of at least 25 s: `RUST_VP_TEST_LIBMPV` and
    /// `RUST_VP_TEST_FILM`. Only a Matroska film with an index tests anything new.
    #[test]
    #[ignore = "needs libmpv and a test film; see the comment"]
    fn the_real_libmpv_draws_the_same_from_a_key_frame_as_from_the_whole_film() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let film = PathBuf::from(std::env::var_os("RUST_VP_TEST_FILM").expect("RUST_VP_TEST_FILM is set"));
        let draw = |way: Way| {
            let mut previews =
                Thumbnailer::new(Path::new(&dll), &egui::Context::default()).expect("libmpv starts");
            [1.0, 24.0, 12.5, 3.3, 7.0, 18.0].map(|seconds| {
                previews.request(&film, f64::NAN, None).expect("ignored");
                if previews.file().is_none() {
                    previews.forget();
                    previews.file = Some(film.clone());
                    previews.way = way;
                    previews.misses = MOST_MISSES;
                }
                let begin = Instant::now();
                previews.request(&film, seconds, None).expect("queued");
                while previews.current().is_none_or(|picture| picture.time != seconds) {
                    assert!(begin.elapsed() < Duration::from_secs(10), "timed out at {seconds}");
                    previews.poll();
                    std::thread::sleep(Duration::from_millis(1));
                }
                println!("{seconds}: {:?}", begin.elapsed());
                assert!(previews.way == way || way == Way::KeyFrame);
                (previews.way == Way::KeyFrame, previews.current().cloned().expect("a picture"))
            })
        };
        let (alone, whole) = (draw(Way::KeyFrame), draw(Way::WholeFilm));
        println!("cut out: {}", alone.iter().filter(|(cut, _)| *cut).count());
        for ((_, alone), (_, whole)) in alone.iter().zip(&whole) {
            assert!(alone == whole, "another picture at {}", alone.time);
        }
        // A film may begin or end in black, but not be black all over.
        let lit = |picture: &Thumbnail| picture.rgba.chunks(4).any(|pixel| pixel[..3] != [0; 3]);
        assert!(alone.iter().any(|(_, picture)| lit(picture)), "nothing but black");
    }
}
