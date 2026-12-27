//! Opens the `libmpv-2.dll` next to this program the way rust-vp does, and says which `vulkan-1.dll`
//! came with it. Fails if libmpv does not load or if that file is not the one we ship.
//! Built with plain `rustc` by the workflows and run from the folder we package.
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
}

fn main() {
    let dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();

    let libmpv = wide(dir.join("libmpv-2.dll").as_os_str());
    // SAFETY: `libmpv` is a NUL-terminated string that outlives the call; the other two are "none".
    if unsafe { LoadLibraryExW(libmpv.as_ptr(), std::ptr::null_mut(), 0) }.is_null() {
        eprintln!("libmpv-2.dll does not load: {}", std::io::Error::last_os_error());
        std::process::exit(1);
    }

    let vulkan = wide("vulkan-1.dll".as_ref());
    let mut path = [0u16; 1024];
    // SAFETY: `vulkan` is NUL-terminated, and the size given is that of `path`.
    let len = unsafe {
        let module = GetModuleHandleW(vulkan.as_ptr());
        GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32)
    };
    let used = std::path::PathBuf::from(OsString::from_wide(&path[..len as usize]));
    println!("libmpv-2.dll loads, with {}", used.display());
    if used.parent() != Some(dir.as_path()) {
        eprintln!("expected the vulkan-1.dll in {}", dir.display());
        std::process::exit(1);
    }
}
