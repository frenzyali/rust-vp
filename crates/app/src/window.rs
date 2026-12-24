//! Remembering where the window was: size, position and "maximised", and making sure that a
//! remembered window is not put somewhere that no longer exists (an unplugged monitor).
use eframe::egui::{Pos2, Vec2, ViewportBuilder, ViewportInfo};

use crate::settings::WindowState;

/// The size of a new window, and the smallest size a window can be made.
const DEFAULT_SIZE: [f32; 2] = [1100.0, 650.0];
pub const MIN_SIZE: [f32; 2] = [640.0, 360.0];

/// The window as it should open: where it was last time, if that is still sensible.
pub fn viewport(saved: Option<&WindowState>) -> ViewportBuilder {
    let builder = ViewportBuilder::default()
        .with_title("rust-vp")
        .with_min_inner_size(MIN_SIZE);
    let Some(saved) = saved.filter(|s| s.is_sane()) else {
        return builder.with_inner_size(DEFAULT_SIZE);
    };
    let builder = builder.with_inner_size([saved.width, saved.height]);
    // The position only when some monitor still shows (part of) that place.
    let builder = if shows_on_a_monitor(saved) { builder.with_position([saved.x, saved.y]) } else { builder };
    builder.with_maximized(saved.maximized)
}

/// What to remember about the window right now, or `None` while there is nothing worth remembering
/// (fullscreen, minimised, or the window has not been placed yet). While maximised, the normal
/// size and place from `previous` are kept, so that un-maximising goes back to them.
pub fn current(info: &ViewportInfo, previous: Option<&WindowState>) -> Option<WindowState> {
    if info.fullscreen == Some(true) || info.minimized == Some(true) {
        return None;
    }
    let scale = info.native_pixels_per_point.unwrap_or(1.0);
    if info.maximized == Some(true) {
        return previous.map(|p| WindowState { maximized: true, ..p.clone() });
    }
    let inner: Vec2 = info.inner_rect?.size();
    let outer: Pos2 = info.outer_rect?.min;
    let state = WindowState { x: outer.x, y: outer.y, width: inner.x, height: inner.y, scale, maximized: false };
    state.is_sane().then_some(state)
}

#[cfg(windows)]
pub fn shows_on_a_monitor(w: &WindowState) -> bool {
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromRect(rect: *const Rect, flags: u32) -> isize;
    }
    const MONITOR_DEFAULTTONULL: u32 = 0; // "no monitor" instead of the nearest one
    // Windows works in pixels; the window state is in points.
    let s = w.scale.max(0.5);
    let rect = Rect {
        left: (w.x * s) as i32,
        top: (w.y * s) as i32,
        right: ((w.x + w.width) * s) as i32,
        bottom: ((w.y + w.height) * s) as i32,
    };
    // SAFETY: `rect` is a valid, initialised RECT that lives for the whole call; the function only
    // reads it and returns a monitor handle (0 = none), which is never dereferenced.
    unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) != 0 }
}

/// Without Windows there is no cheap way to ask: trust the saved position.
#[cfg(not(windows))]
pub fn shows_on_a_monitor(_: &WindowState) -> bool {
    true
}

/// Is `now` somewhere else than `before` (by more than a pixel or two)? Tiny differences are noise.
pub fn moved(before: Option<&WindowState>, now: &WindowState) -> bool {
    let Some(b) = before else { return true };
    let far = |a: f32, c: f32| (a - c).abs() > 1.5;
    b.maximized != now.maximized
        || far(b.x, now.x)
        || far(b.y, now.y)
        || far(b.width, now.width)
        || far(b.height, now.height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Rect;

    fn info(x: f32, y: f32, w: f32, h: f32) -> ViewportInfo {
        ViewportInfo {
            outer_rect: Some(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h + 30.0))),
            inner_rect: Some(Rect::from_min_size(Pos2::new(x + 8.0, y + 30.0), Vec2::new(w, h))),
            native_pixels_per_point: Some(1.5),
            ..Default::default()
        }
    }

    #[test]
    fn a_normal_window_is_remembered_by_outer_position_and_inner_size() {
        let state = current(&info(120.0, 80.0, 1100.0, 650.0), None).expect("remembered");
        assert_eq!((state.x, state.y, state.width, state.height), (120.0, 80.0, 1100.0, 650.0));
        assert_eq!(state.scale, 1.5);
        assert!(!state.maximized);
    }

    #[test]
    fn fullscreen_and_minimised_are_not_remembered() {
        let mut i = info(0.0, 0.0, 1920.0, 1080.0);
        i.fullscreen = Some(true);
        assert_eq!(current(&i, None), None);
        let mut i = info(-32000.0, -32000.0, 160.0, 28.0);
        i.minimized = Some(true);
        assert_eq!(current(&i, None), None);
    }

    #[test]
    fn maximised_keeps_the_normal_size_so_that_restoring_goes_back_to_it() {
        let normal = current(&info(120.0, 80.0, 1100.0, 650.0), None).expect("remembered");
        let mut maximised = info(0.0, 0.0, 1920.0, 1080.0);
        maximised.maximized = Some(true);
        let state = current(&maximised, Some(&normal)).expect("remembered");
        assert!(state.maximized);
        assert_eq!((state.x, state.y, state.width, state.height), (120.0, 80.0, 1100.0, 650.0));
        assert_eq!(current(&maximised, None), None, "nothing known yet: nothing to keep");
    }

    #[test]
    fn a_window_that_is_not_placed_yet_or_is_silly_is_ignored() {
        assert_eq!(current(&ViewportInfo::default(), None), None);
        assert_eq!(current(&info(0.0, 0.0, 10.0, 10.0), None), None, "far too small");
        assert_eq!(current(&info(0.0, 0.0, 100000.0, 650.0), None), None, "far too big");
    }

    #[test]
    fn only_real_movement_counts() {
        let w = WindowState { x: 100.0, y: 100.0, width: 1000.0, height: 600.0, scale: 1.0, maximized: false };
        assert!(moved(None, &w));
        assert!(!moved(Some(&w), &WindowState { x: 100.4, ..w.clone() }));
        assert!(moved(Some(&w), &WindowState { y: 140.0, ..w.clone() }));
        assert!(moved(Some(&w), &WindowState { width: 1200.0, ..w.clone() }));
        assert!(moved(Some(&w), &WindowState { maximized: true, ..w.clone() }));
    }

    #[test]
    fn a_missing_or_silly_saved_window_gives_the_default_one() {
        // Not a panic and not an empty window: the builder is simply the default one.
        let _ = viewport(None);
        let silly = WindowState { x: 0.0, y: 0.0, width: f32::NAN, height: 650.0, scale: 1.0, maximized: false };
        assert!(!silly.is_sane());
        let _ = viewport(Some(&silly));
    }
}
