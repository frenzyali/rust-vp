//! The few things the window needs straight from Windows: putting pixels on it, knowing which part
//! of it was uncovered, its icon, and running timers that are due.

use egui::IconData;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, GetUpdateRect, ReleaseDC, SetDIBitsToDevice, ValidateRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DispatchMessageW, GetSystemMetrics, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, MSG, PM_QS_POSTMESSAGE,
    PM_REMOVE, PeekMessageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON, WM_TIMER,
};
use winit::window::Window;

use super::raster::Area;

/// The window's handle, for the calls below.
fn handle_of(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// How pixels lie in memory, as Windows wants to hear it: `0x00RRGGBB`, the top row first.
fn format(width: i32, height: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    }
}

/// Copies finished pixels onto the window: each area with its pixels, row by row. Windows keeps the
/// video's child window out of it.
pub fn show(window: &Window, pieces: &[(Area, &[u32])]) {
    let Some(handle) = handle_of(window) else { return };
    // SAFETY: the handle is that of a live window of this thread.
    let dc = unsafe { GetDC(Some(handle)) };
    if dc.is_invalid() {
        return;
    }
    for (area, pixels) in pieces {
        if area.is_empty() || pixels.len() < area.pixels() {
            continue;
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let info = BITMAPINFO { bmiHeader: format(width, height), ..Default::default() };
        // SAFETY: `dc` was just handed out for our window. `info` describes `width` x `height` pixels
        // of four bytes, which is what `pixels` holds at least (checked above); both are only read.
        unsafe {
            SetDIBitsToDevice(
                dc,
                area.left,
                area.top,
                width as u32,
                height as u32,
                0,
                0,
                0,
                height as u32,
                pixels.as_ptr().cast(),
                &raw const info,
                DIB_RGB_COLORS,
            );
        }
    }
    // SAFETY: gives back what GetDC handed out above.
    unsafe { ReleaseDC(Some(handle), dc) };
}

/// The part of the window whose pixels are lost and must be drawn again, for example where the
/// video's child window has just made room.
pub fn lost_area(window: &Window) -> Option<Area> {
    let handle = handle_of(window)?;
    let mut rect = RECT::default();
    // SAFETY: a live window of this thread, and a RECT that outlives the call. `false`: do not
    // send an "erase the background" message.
    let any = unsafe { GetUpdateRect(handle, Some(&raw mut rect), false) }.as_bool();
    any.then_some(Area { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom })
}

/// Tells Windows that every part of the window has been drawn.
pub fn all_drawn(window: &Window) {
    if let Some(handle) = handle_of(window) {
        // SAFETY: a live window of this thread; without a rectangle the whole window is meant.
        let _ = unsafe { ValidateRect(Some(handle), None) };
    }
}

/// Runs the timers of this thread that are due. A touchpad keeps scrolling for a moment after the
/// fingers have left it, with the help of such a timer; Windows only looks at timers when there is
/// nothing to paint, so without this the scrolling would stop and then jump.
pub fn run_due_timers() {
    // A timer that misbehaves must not keep us from painting.
    for _ in 0..16 {
        let mut message = MSG::default();
        // SAFETY: `message` is written and read only during these calls, on the thread that runs the
        // event loop. What the timers cause for our window is kept by winit until we are done.
        unsafe {
            if !PeekMessageW(&raw mut message, None, WM_TIMER, WM_TIMER, PM_REMOVE | PM_QS_POSTMESSAGE).as_bool() {
                return;
            }
            DispatchMessageW(&raw const message);
        }
    }
}

/// Gives the window its icon, once in the size for the task bar and once in that for the title bar
/// (Windows' own scaling from one to the other looks rough).
pub fn set_icon(window: &Window, icon: &IconData) {
    let Some(handle) = handle_of(window) else { return };
    // The large one first: setting it also sets a (scaled) small one.
    for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        // SAFETY: only asks for a number.
        let side = unsafe { GetSystemMetrics(metric) };
        let Some(resource) = u32::try_from(side).ok().and_then(|side| icon_resource(icon, side)) else { return };
        // SAFETY: `resource` is a complete icon (see `icon_resource`) that Windows copies; the
        // version number is the one Windows documents.
        let made = unsafe { CreateIconFromResourceEx(&resource, true, 0x0003_0000, side, side, LR_DEFAULTCOLOR) };
        let Ok(made) = made else { return };
        // SAFETY: a live window of this thread and an icon that was just made. The icon is in use
        // for as long as the window is, which is until the program ends.
        unsafe { SendMessageW(handle, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(made.0 as isize))) };
    }
}

/// The icon in the given size, in the form in which icons are stored in programs: a bitmap header
/// (with twice the height), the colours from the bottom row up, and an empty mask.
fn icon_resource(icon: &IconData, side: u32) -> Option<Vec<u8>> {
    let picture = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba.clone())?;
    if side == 0 || side > 1024 {
        return None;
    }
    let picture = image::imageops::resize(&picture, side, side, image::imageops::Lanczos3);
    let mask_row = side.div_ceil(32) as usize * 4;
    let mut out = Vec::with_capacity(40 + (side * side * 4) as usize + mask_row * side as usize);
    out.extend(40_u32.to_le_bytes()); // the size of this header
    out.extend(side.to_le_bytes());
    out.extend((side * 2).to_le_bytes()); // the colours and the mask
    out.extend(1_u16.to_le_bytes());
    out.extend(32_u16.to_le_bytes());
    out.extend([0; 24]); // not compressed, and nothing else to say
    for row in (0..side).rev() {
        for column in 0..side {
            let [red, green, blue, opacity] = picture.get_pixel(column, row).0;
            out.extend([blue, green, red, opacity]);
        }
    }
    out.resize(out.len() + mask_row * side as usize, 0);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_stored_from_the_bottom_up_with_an_empty_mask() {
        // Left red, right blue; the upper row is half transparent.
        let rgba = [[255, 0, 0, 128], [0, 0, 255, 128], [255, 0, 0, 255], [0, 0, 255, 255]].concat();
        let icon = IconData { rgba, width: 2, height: 2 };
        let stored = icon_resource(&icon, 2).expect("an icon");
        assert_eq!(stored.len(), 40 + 16 + 8);
        assert_eq!(stored[..12], [40, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(stored[40..56], [0, 0, 255, 255, 255, 0, 0, 255, 0, 0, 255, 128, 255, 0, 0, 128]);
        assert!(stored[56..].iter().all(|&byte| byte == 0));
        // SAFETY: a complete icon, as above; it is destroyed right away.
        unsafe {
            let made = CreateIconFromResourceEx(&stored, true, 0x0003_0000, 2, 2, LR_DEFAULTCOLOR).expect("Windows takes it");
            windows::Win32::UI::WindowsAndMessaging::DestroyIcon(made).expect("destroyed");
        }
    }

    #[test]
    fn an_impossible_icon_is_refused() {
        assert_eq!(icon_resource(&IconData { rgba: vec![0; 3], width: 1, height: 1 }, 16), None);
        assert_eq!(icon_resource(&IconData { rgba: vec![0; 4], width: 1, height: 1 }, 0), None);
    }
}
