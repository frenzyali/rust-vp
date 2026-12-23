//! The mini player: a small window that stays above other windows, showing only the picture.
//! This module decides which window commands to send; `App` sends them. While the mini player is
//! on, the window's size and place are not remembered (see [`Mini::hides_window`]).
use std::time::{Duration, Instant};

use eframe::egui::{Pos2, Vec2, ViewportCommand, ViewportInfo, WindowLevel};

use crate::settings::WindowState;
use crate::window;

/// Width of the small window (points); the height follows the video's shape within these limits.
const WIDTH: f32 = 480.0;
const HEIGHT_LIMITS: (f32, f32) = (180.0, 360.0);
/// The smallest the small window can be dragged to.
const MIN_SIZE: Vec2 = Vec2::new(320.0, 180.0);
/// Longest wait for the window to leave fullscreen / maximised before shrinking anyway.
const LEAVE_LIMIT: Duration = Duration::from_secs(1);
/// Going back: maximised / fullscreen follow the old size and place after this long, so that the
/// system remembers the old place (not the small one) as the one to return to.
const AFTER_PLACE: Duration = Duration::from_millis(200);
/// After going back, the window still reports the small size for a moment.
const SETTLE: Duration = Duration::from_millis(700);

/// What to go back to.
#[derive(Debug, Clone)]
pub struct Before {
    /// Outer position in screen *pixels* (the small window may move to a screen with another
    /// scale), inner size in points. `None` if the window never reported where it was.
    place: Option<WindowState>,
    maximized: bool,
    fullscreen: bool,
}

#[derive(Default)]
pub enum Mini {
    #[default]
    Off,
    /// Waiting for the window to leave fullscreen / maximised, so that its normal place is known:
    /// since when, and not before when it can be trusted.
    Entering(Before, Instant, Instant),
    On(Before),
    /// Just went back; the commands are still to be sent.
    Leaving(Instant, Vec<ViewportCommand>),
}

/// The size of the small window for a video of this shape (16:9 when unknown).
fn small_size(video: Option<(u32, u32)>) -> Vec2 {
    let shape = match video {
        Some((w, h)) if w > 0 && h > 0 => h as f32 / w as f32,
        _ => 9.0 / 16.0,
    };
    Vec2::new(WIDTH, (WIDTH * shape).round().clamp(HEIGHT_LIMITS.0, HEIGHT_LIMITS.1))
}

impl Mini {
    /// Is the small window (or the way into it) showing?
    pub fn is_on(&self) -> bool {
        matches!(self, Mini::Entering(..) | Mini::On(_))
    }

    /// Must the window's size and place be left unsaved right now?
    pub fn hides_window(&self) -> bool {
        match self {
            Mini::Off => false,
            Mini::Leaving(at, later) => !later.is_empty() || at.elapsed() < SETTLE,
            Mini::Entering(..) | Mini::On(_) => true,
        }
    }

    /// Starts the mini player. Call [`Mini::tick`] every frame afterwards.
    pub fn enter(&mut self, info: &ViewportInfo) {
        if !self.is_on() {
            let before = Before {
                place: None,
                maximized: info.maximized == Some(true),
                fullscreen: info.fullscreen == Some(true),
            };
            let now = Instant::now();
            *self = Mini::Entering(before, now, now);
        }
    }

    /// Shrinks the window once it is a normal window, and finishes going back. `ppp` is egui's
    /// pixels per point.
    pub fn tick(&mut self, info: &ViewportInfo, ppp: f32, video: Option<(u32, u32)>, now: Instant) -> Vec<ViewportCommand> {
        if let Mini::Leaving(at, later) = self
            && now.duration_since(*at) >= AFTER_PLACE
        {
            return std::mem::take(later);
        }
        let Mini::Entering(before, since, ready) = self else { return Vec::new() };
        let mut commands = Vec::new();
        // Windows can bring "maximised" back when fullscreen ends, so keep looking.
        if info.fullscreen == Some(true) {
            commands.push(ViewportCommand::Fullscreen(false));
        }
        if info.maximized == Some(true) {
            before.maximized = true;
            commands.push(ViewportCommand::Maximized(false));
        }
        if now.duration_since(*since) < LEAVE_LIMIT {
            // The size and place arrive a little after fullscreen / maximised has ended.
            if !commands.is_empty() {
                *ready = now + AFTER_PLACE;
                return commands;
            }
            if now < *ready {
                return commands;
            }
        }
        let size = small_size(video);
        let mut position = None;
        if let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect) {
            before.place = Some(WindowState {
                x: outer.min.x * ppp,
                y: outer.min.y * ppp,
                width: inner.width(),
                height: inner.height(),
                scale: ppp,
                maximized: false,
            });
            // The bottom right corner stays where it was, so it also stays on the same screen.
            let border = outer.size() - inner.size();
            position = Some(outer.max - (size + border));
        }
        commands.push(ViewportCommand::MinInnerSize(MIN_SIZE));
        commands.push(ViewportCommand::InnerSize(size));
        commands.extend(position.map(ViewportCommand::OuterPosition));
        commands.push(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        *self = Mini::On(before.clone());
        commands
    }

    /// Ends the mini player. `fullscreen`: go to fullscreen whatever the window was before.
    pub fn leave(&mut self, ppp: f32, fullscreen: bool) -> Vec<ViewportCommand> {
        let (before, shrunk) = match self {
            Mini::Entering(before, ..) => (before.clone(), false),
            Mini::On(before) => (before.clone(), true),
            Mini::Off | Mini::Leaving(..) => return Vec::new(),
        };
        let mut commands = vec![ViewportCommand::WindowLevel(WindowLevel::Normal)];
        if shrunk {
            commands.push(ViewportCommand::Maximized(false));
            commands.push(ViewportCommand::MinInnerSize(window::MIN_SIZE.into()));
            if let Some(place) = &before.place {
                // Position first: the size is then measured with that screen's scale. A screen
                // that has been unplugged meanwhile is not used.
                if window::shows_on_a_monitor(&WindowState {
                    x: place.x / place.scale,
                    y: place.y / place.scale,
                    ..place.clone()
                }) {
                    commands.push(ViewportCommand::OuterPosition(Pos2::new(place.x / ppp, place.y / ppp)));
                }
                commands.push(ViewportCommand::InnerSize(Vec2::new(place.width, place.height)));
            }
        }
        let mut later = Vec::new();
        if before.maximized {
            later.push(ViewportCommand::Maximized(true));
        }
        if before.fullscreen || fullscreen {
            later.push(ViewportCommand::Fullscreen(true));
        }
        *self = Mini::Leaving(Instant::now(), later);
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Rect;

    fn info(maximized: bool, fullscreen: bool) -> ViewportInfo {
        ViewportInfo {
            outer_rect: Some(Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(1116.0, 689.0))),
            inner_rect: Some(Rect::from_min_size(Pos2::new(108.0, 81.0), Vec2::new(1100.0, 650.0))),
            maximized: Some(maximized),
            fullscreen: Some(fullscreen),
            ..Default::default()
        }
    }

    /// What is sent a moment after going back.
    fn later(mini: &mut Mini) -> Vec<ViewportCommand> {
        mini.tick(&info(false, false), 1.0, None, Instant::now() + AFTER_PLACE)
    }

    #[test]
    fn the_small_window_follows_the_shape_of_the_video() {
        assert_eq!(small_size(None), Vec2::new(480.0, 270.0));
        assert_eq!(small_size(Some((640, 480))), Vec2::new(480.0, 360.0));
        assert_eq!(small_size(Some((2390, 1000))), Vec2::new(480.0, 201.0));
        assert_eq!(small_size(Some((1080, 1920))), Vec2::new(480.0, 360.0), "tall video");
        assert_eq!(small_size(Some((0, 0))), Vec2::new(480.0, 270.0));
    }

    #[test]
    fn a_normal_window_shrinks_into_its_corner_and_comes_back() {
        let mut mini = Mini::default();
        mini.enter(&info(false, false));
        let commands = mini.tick(&info(false, false), 1.5, None, Instant::now());
        assert!(commands.contains(&ViewportCommand::InnerSize(Vec2::new(480.0, 270.0))));
        assert!(commands.contains(&ViewportCommand::OuterPosition(Pos2::new(1216.0 - 496.0, 739.0 - 309.0))));
        assert!(commands.contains(&ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop)));
        assert!(mini.hides_window());

        // Now on a screen with another scale: the same pixels, the same size in points.
        let commands = mini.leave(1.0, false);
        assert!(commands.contains(&ViewportCommand::OuterPosition(Pos2::new(150.0, 75.0))));
        assert!(commands.contains(&ViewportCommand::InnerSize(Vec2::new(1100.0, 650.0))));
        assert!(commands.contains(&ViewportCommand::WindowLevel(WindowLevel::Normal)));
        assert!(!commands.contains(&ViewportCommand::Maximized(true)));
        assert!(!mini.is_on());
        assert!(mini.hides_window(), "the small size is still reported for a moment");
    }

    #[test]
    fn maximised_and_fullscreen_are_left_first_and_brought_back() {
        let mut mini = Mini::default();
        mini.enter(&info(false, true));
        assert_eq!(mini.tick(&info(false, true), 1.0, None, Instant::now()), vec![ViewportCommand::Fullscreen(false)]);
        assert_eq!(mini.tick(&info(true, false), 1.0, None, Instant::now()), vec![ViewportCommand::Maximized(false)]);
        assert!(mini.tick(&info(false, false), 1.0, None, Instant::now()).is_empty(), "size not trusted yet");
        assert!(!mini.tick(&info(false, false), 1.0, None, Instant::now() + AFTER_PLACE).is_empty());
        mini.leave(1.0, false);
        assert_eq!(later(&mut mini), vec![ViewportCommand::Maximized(true), ViewportCommand::Fullscreen(true)]);
    }

    #[test]
    fn fullscreen_from_the_small_window() {
        let mut mini = Mini::default();
        mini.enter(&info(false, false));
        mini.tick(&info(false, false), 1.0, None, Instant::now());
        assert!(!mini.leave(1.0, true).contains(&ViewportCommand::Fullscreen(true)), "not before the old place");
        assert!(mini.leave(1.0, false).is_empty(), "already back");
        assert!(mini.hides_window());
        assert_eq!(later(&mut mini), vec![ViewportCommand::Fullscreen(true)]);
    }
}
