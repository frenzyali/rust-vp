//! Asks Windows whether HDR is switched on for a screen (issue 136).
//!
//! Only on Windows; elsewhere the video is drawn with OpenGL (`video.rs`), which has no HDR output.

use std::ffi::c_void;
use std::mem::size_of;

/// `LUID`: the number of a graphics card.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Adapter {
    low: u32,
    high: i32,
}

/// `DISPLAYCONFIG_PATH_INFO`: a graphics card's output and the screen it leads to. What is not used
/// here is only named by its place.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct ScreenPath {
    source: [u32; 5],
    adapter: Adapter,
    target: u32,
    rest_of_target: [u32; 9],
    flags: u32,
}

/// `DISPLAYCONFIG_MODE_INFO`, which Windows insists on handing over as well.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Mode([u64; 8]);

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`, with its header.
#[derive(Default)]
#[repr(C)]
struct ColorInfo {
    kind: u32,
    size: u32,
    adapter: Adapter,
    target: u32,
    flags: u32,
    encoding: u32,
    bits: u32,
}

// The sizes in Windows' own headers.
const _: () = assert!(size_of::<ScreenPath>() == 72);
const _: () = assert!(size_of::<Mode>() == 64);
const _: () = assert!(size_of::<ColorInfo>() == 32);

const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO: u32 = 9;
/// `advancedColorEnabled`.
const ADVANCED_COLOR_ENABLED: u32 = 1 << 1;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(
        flags: u32,
        path_count: *mut u32,
        paths: *mut ScreenPath,
        mode_count: *mut u32,
        modes: *mut Mode,
        topology: *mut c_void,
    ) -> i32;
    fn DisplayConfigGetDeviceInfo(info: *mut ColorInfo) -> i32;
}

/// Whether these `ColorInfo::flags` mean that HDR is switched on. Newer versions of Windows also set
/// this for normal screens with "automatic colour management". That does no harm: libmpv looks at the
/// screen itself before it draws HDR (see `HDR_OUTPUT` in `lib.rs`).
fn shows_hdr(flags: u32) -> bool {
    flags & ADVANCED_COLOR_ENABLED != 0
}

/// Whether HDR is switched on in Windows for at least one of the screens in use. `false` if Windows
/// does not say (before Windows 10, or while screens are being plugged in).
pub(crate) fn is_on() -> bool {
    screens().iter().any(|screen| {
        let mut info = ColorInfo {
            kind: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: size_of::<ColorInfo>() as u32,
            adapter: screen.adapter,
            target: screen.target,
            ..ColorInfo::default()
        };
        // SAFETY: `info` begins with the header that says what is asked for and how large it is.
        let rc = unsafe { DisplayConfigGetDeviceInfo(&raw mut info) };
        rc == 0 && shows_hdr(info.flags)
    })
}

/// The screens in use; empty if Windows does not say.
fn screens() -> Vec<ScreenPath> {
    let (mut path_count, mut mode_count) = (0, 0);
    // SAFETY: both pointers are to numbers of ours that outlive the call.
    let rc = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &raw mut path_count, &raw mut mode_count)
    };
    if rc != 0 {
        return Vec::new();
    }
    let mut paths = vec![ScreenPath::default(); path_count as usize];
    let mut modes = vec![Mode::default(); mode_count as usize];
    // SAFETY: the two lists have room for as many items as the counts say, and Windows writes no
    // more than that. The last pointer must be null for this kind of question.
    let rc = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut path_count,
            paths.as_mut_ptr(),
            &raw mut mode_count,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    if rc != 0 {
        return Vec::new();
    }
    paths.truncate(path_count as usize);
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_counts_only_while_it_is_switched_on() {
        assert!(!shows_hdr(0), "a normal screen");
        assert!(!shows_hdr(0b0001), "could show HDR, but it is switched off");
        assert!(shows_hdr(0b0011), "switched on");
    }

    #[test]
    fn asking_windows_does_no_harm() {
        // The answer depends on the PC; a build machine may have no screen at all.
        let _ = is_on();
    }
}
