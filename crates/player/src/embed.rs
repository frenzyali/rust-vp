//! A child window that libmpv draws into with Direct3D, so that decoded frames are not copied
//! (issue 75: far less memory than copying them into OpenGL). The window always lies above what egui paints, so wherever
//! egui shows something over the picture (menus, fullscreen controls, previews, the online
//! subtitles window) a hole of that shape is cut out of it.
//!
//! Only on Windows; elsewhere the video is drawn with OpenGL (`video.rs`).

use std::time::Duration;

mod win {
    use std::ffi::c_void;

    pub(super) type Hwnd = *mut c_void;
    pub(super) type Region = *mut c_void;

    pub(super) const WS_CHILD: u32 = 0x4000_0000;
    /// A disabled window lets the mouse through to its parent, so the UI keeps the clicks.
    pub(super) const WS_DISABLED: u32 = 0x0800_0000;
    pub(super) const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    pub(super) const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    pub(super) const SS_BLACKRECT: u32 = 0x0000_0004;
    pub(super) const SWP_NOACTIVATE: u32 = 0x0010;
    pub(super) const SWP_SHOWWINDOW: u32 = 0x0040;
    pub(super) const SW_HIDE: i32 = 0;
    pub(super) const RGN_DIFF: i32 = 4;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub(super) fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        pub(super) fn SetWindowPos(
            window: Hwnd,
            after: Hwnd,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> i32;
        pub(super) fn ShowWindow(window: Hwnd, command: i32) -> i32;
        pub(super) fn SetWindowRgn(window: Hwnd, region: Region, redraw: i32) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        pub(super) fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Region;
        pub(super) fn CombineRgn(into: Region, a: Region, b: Region, mode: i32) -> i32;
        pub(super) fn DeleteObject(object: *mut c_void) -> i32;
    }
}

/// The video's own window, a child of the program's window. Windows destroys it with its parent.
pub(crate) struct ChildWindow {
    handle: isize,
    /// Where it was last put (x, y, width, height in pixels); `None` while hidden.
    shown_at: Option<[i32; 4]>,
    /// The holes last cut (left, top, right, bottom in pixels, relative to the window).
    holes: Vec<[i32; 4]>,
}

/// Where egui shows something above the panels: windows, menus, popups, floating bars, tooltips.
fn overlay_rects(ctx: &egui::Context) -> Vec<egui::Rect> {
    ctx.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|layer| layer.order != egui::Order::Background)
            .filter_map(|layer| memory.area_rect(layer.id))
            .collect()
    })
}

/// The hole that `over` needs in a video window covering `rect`: left, top, right, bottom in
/// pixels, relative to the window. `None` if they do not overlap, or if `over` covers the whole
/// picture (which would leave nothing to watch).
fn hole_in(rect: egui::Rect, over: egui::Rect, scale: f32) -> Option<[i32; 4]> {
    if over.contains_rect(rect) || !over.intersects(rect) {
        return None;
    }
    let part = over.intersect(rect);
    let pixels = |points: f32| (points * scale).round() as i32;
    Some([
        pixels(part.min.x - rect.min.x),
        pixels(part.min.y - rect.min.y),
        pixels(part.max.x - rect.min.x),
        pixels(part.max.y - rect.min.y),
    ])
}

impl ChildWindow {
    /// Makes the (still hidden) child window of `parent`; `None` if that is not possible.
    pub(crate) fn create(parent: &impl raw_window_handle::HasWindowHandle) -> Option<Self> {
        use raw_window_handle::RawWindowHandle;

        let RawWindowHandle::Win32(parent) = parent.window_handle().ok()?.as_raw() else {
            return None;
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let style = win::WS_CHILD
            | win::WS_DISABLED
            | win::WS_CLIPSIBLINGS
            | win::WS_CLIPCHILDREN
            | win::SS_BLACKRECT;
        // SAFETY: `class` is a NUL-terminated name of a system window class, the parent is a live
        // window (its handle is borrowed for this call), and this is its thread.
        let window = unsafe {
            win::CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                style,
                0,
                0,
                16,
                16,
                parent.hwnd.get() as win::Hwnd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (!window.is_null()).then_some(Self {
            handle: window as isize,
            shown_at: None,
            holes: Vec::new(),
        })
    }

    /// A window of its own that is never shown, for tests: they have no program window.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        const WS_POPUP: u32 = 0x8000_0000;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let none = std::ptr::null_mut();
        // SAFETY: `class` is a NUL-terminated name of a system window class; a window without a
        // parent is allowed for this style.
        let window = unsafe {
            win::CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | win::WS_DISABLED,
                0,
                0,
                320,
                180,
                none,
                none,
                none,
                none,
            )
        };
        assert!(!window.is_null());
        Self {
            handle: window as isize,
            shown_at: None,
            holes: Vec::new(),
        }
    }

    /// The window's number, as libmpv's `wid` option takes it.
    pub(crate) fn id(&self) -> i64 {
        self.handle as i64
    }

    /// Puts the window over `rect` (egui points) with holes for what egui shows above it, or
    /// hides it. Call once per frame.
    pub(crate) fn place(&mut self, ctx: &egui::Context, rect: egui::Rect, visible: bool) {
        let scale = ctx.pixels_per_point();
        let pixels = |points: f32| (points * scale).round() as i32;
        let wanted = visible.then(|| {
            [
                pixels(rect.min.x),
                pixels(rect.min.y),
                pixels(rect.width()),
                pixels(rect.height()),
            ]
        });
        let mut holes: Vec<[i32; 4]> = Vec::new();
        if visible {
            holes.extend(
                overlay_rects(ctx)
                    .into_iter()
                    .filter_map(|over| hole_in(rect, over, scale)),
            );
            // The list comes from a set: give it a fixed order, so that it can be compared.
            holes.sort_unstable();
        }
        // Areas shown later in a frame are only known in the next one, and a closed one is only
        // forgotten a frame later: keep frames coming while there are holes.
        if !holes.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if wanted == self.shown_at && holes == self.holes {
            return;
        }
        ctx.request_repaint();
        self.shown_at = wanted;
        self.holes = holes;
        self.apply();
    }

    fn apply(&self) {
        let window = self.handle as win::Hwnd;
        let Some([x, y, width, height]) = self.shown_at else {
            // SAFETY: our own child window, used on the thread that made it.
            unsafe { win::ShowWindow(window, win::SW_HIDE) };
            return;
        };
        // SAFETY: our own child window, used on the thread that made it. The regions are made
        // here; the temporary ones are deleted here, and the final one belongs to the system once
        // SetWindowRgn has accepted it.
        unsafe {
            win::SetWindowPos(
                window,
                std::ptr::null_mut(),
                x,
                y,
                width,
                height,
                win::SWP_NOACTIVATE | win::SWP_SHOWWINDOW,
            );
            let mut region: win::Region = std::ptr::null_mut();
            if !self.holes.is_empty() {
                region = win::CreateRectRgn(0, 0, width, height);
                for &[left, top, right, bottom] in &self.holes {
                    let cut = win::CreateRectRgn(left, top, right, bottom);
                    win::CombineRgn(region, region, cut, win::RGN_DIFF);
                    win::DeleteObject(cut);
                }
            }
            // A null region means "the whole window".
            if win::SetWindowRgn(window, region, 1) == 0 && !region.is_null() {
                win::DeleteObject(region);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))
    }

    #[test]
    fn a_hole_is_the_overlap_in_window_pixels() {
        let video = rect(10.0, 20.0, 100.0, 50.0);
        let menu = rect(90.0, 60.0, 40.0, 40.0);
        assert_eq!(hole_in(video, menu, 2.0), Some([160, 80, 200, 100]));
    }

    #[test]
    fn no_hole_for_what_is_elsewhere_or_covers_everything() {
        let video = rect(0.0, 0.0, 100.0, 50.0);
        assert_eq!(hole_in(video, rect(0.0, 60.0, 100.0, 20.0), 1.0), None);
        assert_eq!(hole_in(video, rect(-5.0, -5.0, 200.0, 200.0), 1.0), None);
    }
}
