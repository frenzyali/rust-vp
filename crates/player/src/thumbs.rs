//! Seek-bar previews: small pictures of other moments of the file you are watching.
//!
//! The playing video cannot be used for this without disturbing it, so a second, silent libmpv
//! is started the first time you hover the seek bar. It never plays: it jumps to the moment asked
//! for (to the nearest key frame, which is fast and at most a second or two off), draws one small
//! frame into memory with libmpv's software renderer, and hands the picture over.
//!
//! Only one jump is ever in progress, and only the newest wish counts, so fast mouse movement
//! cannot build up a backlog. Finished pictures are kept (a small cache), so moving back over the
//! same places is instant. Everything happens on the UI thread, without waiting: libmpv's answers
//! are read in [`Thumbnailer::poll`], which the player calls from `poll_events`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::mpv::{self, Event, Mpv, RenderContext};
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

/// The second libmpv and what it is doing.
pub(crate) struct Thumbnailer {
    // Field order matters: the render context must be dropped before its libmpv instance.
    render: RenderContext,
    mpv: Mpv,
    /// The file loaded into the second instance, if any.
    file: Option<PathBuf>,
    /// libmpv has finished loading `file`.
    file_loaded: bool,
    /// libmpv has said that the current jump (or the first load) is done.
    restarted: bool,
    /// When it said so.
    restarted_at: Option<Instant>,
    /// A frame has been taken from libmpv since the current jump (or load) started.
    frame_taken: bool,
    /// The moment being drawn now, if a jump is under way.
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
        let render = mpv.create_sw_render_context(repaint.clone())?;
        Ok(Self {
            render,
            mpv,
            file: None,
            file_loaded: false,
            restarted: false,
            restarted_at: None,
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
            return self.load(file, seconds, aspect);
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

    /// Loads another file into the second instance, starting at `seconds` (which also draws the
    /// first picture).
    fn load(&mut self, file: &Path, seconds: f64, aspect: Option<f64>) -> Result<(), PlayerError> {
        let text = file.to_str().ok_or_else(|| {
            PlayerError::OpenFailed("the file name cannot be passed to the player".to_owned())
        })?;
        self.forget();
        self.size = (width_for(aspect.unwrap_or(16.0 / 9.0)), HEIGHT);
        let start = format!("start={seconds}");
        self.mpv
            .command_async(0, &["loadfile", text, "replace", "-1", start.as_str()])?;
        self.file = Some(file.to_path_buf());
        self.in_flight = Some(seconds);
        Ok(())
    }

    /// Lets go of the file (so that it can be deleted or renamed again) and drops its pictures.
    pub(crate) fn release(&mut self) {
        self.forget();
        // Ignored on purpose: if the instance cannot be told to stop, it only keeps the file open.
        let _ = self.mpv.command_async(0, &["stop"]);
    }

    /// Clears everything that belongs to the current file.
    fn forget(&mut self) {
        self.file = None;
        self.file_loaded = false;
        self.restarted = false;
        self.restarted_at = None;
        self.frame_taken = false;
        self.in_flight = None;
        self.wanted = None;
        self.cache.clear();
        self.current = None;
    }

    /// Reads what libmpv has to say, draws the picture if a jump has finished, and starts the next
    /// jump if one is wanted. Never waits.
    pub(crate) fn poll(&mut self) {
        // First of all, and even before the jump is reported as done: libmpv holds that report back
        // until the new frame has been taken.
        if self.render.frame_ready() {
            self.render.take_frame();
            self.frame_taken = true;
        }
        while let Some(event) = self.mpv.next_event() {
            match event {
                Event::FileLoaded => self.file_loaded = true,
                Event::PlaybackRestart => {
                    self.restarted = true;
                    self.restarted_at = Some(Instant::now());
                }
                Event::EndFile { reason, .. } if reason == mpv::END_FILE_REASON_ERROR => {
                    // This file cannot be previewed: give up on it quietly. The main player
                    // reports real playback problems itself.
                    self.in_flight = None;
                    self.wanted = None;
                    self.file_loaded = false;
                }
                _ => {}
            }
        }
        if let Some(seconds) = self.in_flight
            && self.file_loaded
            && self.restarted
        {
            let patient = self.restarted_at.is_some_and(|at| at.elapsed() > FRAME_PATIENCE);
            // Drawn only now, so that it is the newest frame, not one from before the jump.
            if self.frame_taken || self.render.frame_ready() || patient {
                self.draw(seconds);
                self.in_flight = None;
            }
        }
        self.advance();
    }

    /// Starts the next jump, if the instance is free and a moment is wanted.
    fn advance(&mut self) {
        if self.in_flight.is_some() || !(self.file_loaded && self.restarted) {
            return;
        }
        let Some(seconds) = self.wanted.take() else {
            return;
        };
        let text = seconds.to_string();
        if self
            .mpv
            .command_async(0, &["seek", text.as_str(), "absolute+keyframes"])
            .is_ok()
        {
            self.in_flight = Some(seconds);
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
}
