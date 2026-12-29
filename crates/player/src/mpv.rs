//! A thin, safe layer over libmpv, loaded at run time from `libmpv-2.dll`.
//!
//! We do not link libmpv at build time (no `libmpv2` crate, no `mpv.lib`): the DLL is opened with
//! `libloading` when the player starts. A missing DLL therefore becomes a normal
//! [`PlayerError::LibMpvMissing`] instead of a crash at program start, and the build needs no
//! import library.
//!
//! The function signatures, structs and numbers below are copied from mpv's `client.h`,
//! `render.h`, `render_gl.h` and `stream_cb.h` (client API 2.x). Only what the player uses is declared.
//!
//! Everything here is meant for the UI thread. libmpv itself is thread-safe, but the two
//! callbacks below (`wake_callback`) may run on any thread, so they only ask egui to repaint.

use std::borrow::Cow;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_ulong, c_void};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use libloading::Library;

use crate::rtx::VideoParams;
use crate::{Chapter, PlayerError};

/// File name of libmpv, looked up in the program's own folder only.
pub(crate) const DLL_NAME: &str = "libmpv-2.dll";

/// The client API major version this code is written against (`MPV_MAKE_VERSION(2, x)`).
const API_MAJOR: c_ulong = 2;

/// Options that must be accepted, or the player cannot work.
const REQUIRED_OPTIONS: &[(&str, &str)] = &[
    // Draw through the render API (our OpenGL context) instead of opening mpv's own window.
    ("vo", "libmpv"),
    // Let the volume go to 150 %, as the contract in CONTEXT.md section 4 promises.
    ("volume-max", "150"),
];

/// Options that are nice to have. A libmpv build that lacks one is still usable, so a refusal is
/// ignored on purpose.
const OPTIONAL_OPTIONS: &[(&str, &str)] = &[
    ("config", "no"),                 // ignore the user's own mpv.conf: same behaviour everywhere
    ("terminal", "no"),               // nothing on a console
    ("idle", "yes"),                  // stay alive with no file loaded
    ("keep-open", "yes"),             // stay on the last frame at the end of a file
    // Hardware decoding. Windows' own decoder first: on an NVIDIA card `auto-safe` alone takes
    // NVIDIA's, which costs much more memory (issue 75). `auto-safe` stays as the fallback.
    ("hwdec", "d3d11va-copy,auto-safe"),
    ("input-default-bindings", "no"), // our UI handles the keyboard, not mpv
    ("input-vo-keyboard", "no"),
    ("osc", "no"), // our UI draws the controls
    ("ytdl", "no"), // never start youtube-dl or yt-dlp
];

/// Options of the second, silent instance that draws seek-bar previews (see `thumbs.rs`). It
/// draws into memory (software rendering), makes no sound, decodes in software, and stays paused.
const THUMBNAIL_REQUIRED_OPTIONS: &[(&str, &str)] = &[("vo", "libmpv"), ("ao", "null")];

/// Nice-to-have options of the preview instance; a refusal is ignored, as for the main one.
const THUMBNAIL_OPTIONAL_OPTIONS: &[(&str, &str)] = &[
    ("config", "no"),
    ("terminal", "no"),
    ("idle", "yes"),
    ("keep-open", "yes"),
    ("pause", "yes"),                 // never plays: it only shows the frame after a seek
    ("aid", "no"),                    // no sound track needed
    ("sid", "no"),                    // no subtitles in a preview
    ("hwdec", "no"),                  // the software renderer cannot use hardware frames
    ("hr-seek", "no"),                // jump to the nearest key frame: fast, a second off at most
    ("cache", "no"),
    ("autoload-files", "no"),         // do not search the folder again for every picture
    // Only one picture is ever needed, so nothing that comes after it should be read or decoded:
    // each further picture of a 4K film takes 12 to 30 MB. By default a second one is decoded to
    // know when to show it, and a second of the film is read ahead.
    ("untimed", "yes"),
    ("demuxer-readahead-secs", "0"),
    ("demuxer-max-bytes", "1MiB"),
    // Four threads share the work on one frame. The default is one frame per thread, which has to
    // read further frames before it hands over the first: slower for a single picture, more memory.
    // AV1 has to be told separately ("low delay") not to work on several frames at once.
    ("vd-lavc-threads", "4"),
    ("vd-lavc-o", "thread_type=slice,flags=+low_delay"),
    ("vd-lavc-fast", "yes"),
    ("audio-display", "no"),
    ("osc", "no"),
    ("ytdl", "no"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
];

/// Helpers that libmpv starts by itself (each a script with a thread of its own): the statistics
/// page, the console and others that only mpv's own key bindings can open. Those are switched off, so
/// nothing in the program can reach them; together they take 2 MB in every instance.
const UNUSED_SCRIPTS: &[&str] = &[
    "load-stats-overlay",
    "load-console",
    "load-auto-profiles",
    "load-select",
    "load-positioning",
    "load-commands",
    "load-context-menu",
];

// `mpv_format` values.
const FORMAT_STRING: c_int = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const FORMAT_NODE: c_int = 6;
const FORMAT_NODE_ARRAY: c_int = 7;
const FORMAT_NODE_MAP: c_int = 8;

// `mpv_event_id` values.
const EVENT_NONE: c_int = 0;
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PLAYBACK_RESTART: c_int = 21;
const EVENT_PROPERTY_CHANGE: c_int = 22;

/// `mpv_end_file_reason`: the file played to its end.
pub(crate) const END_FILE_REASON_EOF: c_int = 0;
/// `mpv_end_file_reason`: playback failed.
pub(crate) const END_FILE_REASON_ERROR: c_int = 4;

// `mpv_error` values that say why a file could not be played.
/// Something went wrong, without a value of its own.
const ERROR_GENERIC: i64 = -20;
/// The file could not be opened (missing, damaged, or not reachable).
pub(crate) const ERROR_LOADING_FAILED: c_int = -13;
/// The sound output could not be started.
pub(crate) const ERROR_AO_INIT_FAILED: c_int = -14;
/// The video output could not be started.
pub(crate) const ERROR_VO_INIT_FAILED: c_int = -15;
/// The file has nothing to play.
pub(crate) const ERROR_NOTHING_TO_PLAY: c_int = -16;
/// libmpv does not recognise the file format.
pub(crate) const ERROR_UNKNOWN_FORMAT: c_int = -17;
/// The file uses something that is not supported.
pub(crate) const ERROR_UNSUPPORTED: c_int = -18;
/// The file uses something that is not implemented.
pub(crate) const ERROR_NOT_IMPLEMENTED: c_int = -19;

// `mpv_render_param_type` values.
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const RENDER_PARAM_OPENGL_FBO: c_int = 3;
const RENDER_PARAM_FLIP_Y: c_int = 4;
const RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;
const RENDER_PARAM_SKIP_RENDERING: c_int = 13;
// The software renderer's parameters (drawing into a plain memory buffer).
const RENDER_PARAM_SW_SIZE: c_int = 17;
const RENDER_PARAM_SW_FORMAT: c_int = 18;
const RENDER_PARAM_SW_STRIDE: c_int = 19;
const RENDER_PARAM_SW_POINTER: c_int = 20;

/// `MPV_RENDER_UPDATE_FRAME`: a new video frame is ready to be drawn.
const RENDER_UPDATE_FRAME: u64 = 1;

/// Properties we follow. Their values fill `Player::state()`; libmpv sends the current value
/// once when we start observing, then every change.
const OBSERVED: &[(&str, c_int)] = &[
    ("time-pos", FORMAT_DOUBLE),
    ("duration", FORMAT_DOUBLE),
    ("pause", FORMAT_FLAG),
    ("volume", FORMAT_DOUBLE),
    ("mute", FORMAT_FLAG),
    ("speed", FORMAT_DOUBLE),
    ("sub-delay", FORMAT_DOUBLE),
    ("sub-scale", FORMAT_DOUBLE),
    ("audio-delay", FORMAT_DOUBLE),
    ("path", FORMAT_STRING),
    // The video as it is stored and meant to be seen, as a tree. Not `dwidth` and `dheight`: those
    // are taken after the filters, so RTX upscaling would change them.
    ("video-params", FORMAT_NODE),
    // The width of the frames after the filters: tells whether they were enlarged.
    ("video-out-params/w", FORMAT_INT64),
    // The size of the window and of the black bars in it, as a tree.
    ("osd-dimensions", FORMAT_NODE),
    ("eof-reached", FORMAT_FLAG),
    // Where in the file libmpv is reading, in bytes (see `ahead.rs`).
    ("stream-pos", FORMAT_INT64),
    // The audio, video and subtitle tracks of the file, as a tree (`MPV_FORMAT_NODE`).
    ("track-list", FORMAT_NODE),
    // The file's chapters, as the same kind of tree.
    ("chapter-list", FORMAT_NODE),
    // Which hardware decoder is in use ("no" or empty when none).
    ("hwdec-current", FORMAT_STRING),
];

/// mpv's opaque handle (`mpv_handle`).
#[repr(C)]
pub(crate) struct MpvHandle {
    _private: [u8; 0],
}

/// mpv's opaque render context (`mpv_render_context`).
#[repr(C)]
pub(crate) struct RenderContextHandle {
    _private: [u8; 0],
}

/// `mpv_event`.
#[repr(C)]
struct RawEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

/// `mpv_event_property`.
#[repr(C)]
struct RawEventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

/// The first two fields of `mpv_event_end_file` (the rest is not needed).
#[repr(C)]
struct RawEndFile {
    reason: c_int,
    error: c_int,
}

/// The value part of `mpv_node`. Only the members we read are declared; the union is still as
/// big as C's (8 bytes).
#[repr(C)]
union RawNodeValue {
    string: *mut c_char,
    flag: c_int,
    int64: i64,
    double: f64,
    list: *mut RawNodeList,
}

/// `mpv_node`: a value with a format tag (a tree when it holds a list).
#[repr(C)]
struct RawNode {
    value: RawNodeValue,
    format: c_int,
}

/// `mpv_node_list`: the items of an array or map node. `keys` is only set for maps.
#[repr(C)]
struct RawNodeList {
    num: c_int,
    values: *mut RawNode,
    keys: *mut *mut c_char,
}

/// `mpv_render_param`: a type tag and a pointer to its value.
// The fields are only written here and read by libmpv, which the compiler cannot see.
#[allow(dead_code)]
#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

/// `mpv_opengl_init_params`.
// Only written here, read by libmpv (see `RenderParam`).
#[allow(dead_code)]
#[repr(C)]
struct OpenGlInitParams {
    get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    get_proc_address_ctx: *mut c_void,
}

/// `mpv_opengl_fbo`.
// Only written here, read by libmpv (see `RenderParam`).
#[allow(dead_code)]
#[repr(C)]
struct OpenGlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

/// `mpv_stream_cb_info`: how libmpv reads a film that we keep in memory.
// Only written here, read by libmpv (see `RenderParam`).
#[allow(dead_code)]
#[repr(C)]
struct RawStreamInfo {
    cookie: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, u64) -> i64>,
    seek: Option<unsafe extern "C" fn(*mut c_void, i64) -> i64>,
    size: Option<unsafe extern "C" fn(*mut c_void) -> i64>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
    cancel: Option<unsafe extern "C" fn(*mut c_void)>,
}

type CallbackFn = Option<unsafe extern "C" fn(*mut c_void)>;
type OpenStreamFn = unsafe extern "C" fn(*mut c_void, *mut c_char, *mut RawStreamInfo) -> c_int;

type ClientApiVersionFn = unsafe extern "C" fn() -> c_ulong;
type ErrorStringFn = unsafe extern "C" fn(c_int) -> *const c_char;
type CreateFn = unsafe extern "C" fn() -> *mut MpvHandle;
type InitializeFn = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type TerminateDestroyFn = unsafe extern "C" fn(*mut MpvHandle);
type SetOptionStringFn = unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type CommandAsyncFn = unsafe extern "C" fn(*mut MpvHandle, u64, *const *const c_char) -> c_int;
type SetPropertyAsyncFn =
    unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int, *mut c_void) -> c_int;
type ObservePropertyFn = unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int;
type WaitEventFn = unsafe extern "C" fn(*mut MpvHandle, f64) -> *mut RawEvent;
type SetWakeupCallbackFn = unsafe extern "C" fn(*mut MpvHandle, CallbackFn, *mut c_void);
type StreamAddFn =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *mut c_void, OpenStreamFn) -> c_int;
type RenderContextCreateFn =
    unsafe extern "C" fn(*mut *mut RenderContextHandle, *mut MpvHandle, *mut RenderParam) -> c_int;
type RenderSetUpdateCallbackFn =
    unsafe extern "C" fn(*mut RenderContextHandle, CallbackFn, *mut c_void);
type RenderUpdateFn = unsafe extern "C" fn(*mut RenderContextHandle) -> u64;
type RenderRenderFn = unsafe extern "C" fn(*mut RenderContextHandle, *mut RenderParam) -> c_int;
type RenderFreeFn = unsafe extern "C" fn(*mut RenderContextHandle);

/// How libmpv asks us for OpenGL functions (eframe's `get_proc_address`).
pub(crate) type GlLoaderFn = dyn Fn(&CStr) -> *const c_void + Send + Sync;

/// The functions we call, plus the library that keeps them valid.
struct Api {
    client_api_version: ClientApiVersionFn,
    error_string: ErrorStringFn,
    create: CreateFn,
    initialize: InitializeFn,
    terminate_destroy: TerminateDestroyFn,
    set_option_string: SetOptionStringFn,
    command_async: CommandAsyncFn,
    set_property_async: SetPropertyAsyncFn,
    observe_property: ObservePropertyFn,
    wait_event: WaitEventFn,
    set_wakeup_callback: SetWakeupCallbackFn,
    stream_add: StreamAddFn,
    render_context_create: RenderContextCreateFn,
    render_set_update_callback: RenderSetUpdateCallbackFn,
    render_update: RenderUpdateFn,
    render_render: RenderRenderFn,
    render_free: RenderFreeFn,
    // Keeps the DLL loaded for as long as the function pointers above can be called. It is the
    // last field so it is dropped last.
    _lib: Library,
}

/// An error together with the system's own reason, which `libloading` leaves out of its text (issue
/// 123): a missing dependency, a blocked file and a damaged one would all read the same.
fn with_reason(error: &dyn std::error::Error) -> String {
    match error.source() {
        Some(reason) => format!("{error} ({reason})"),
        None => error.to_string(),
    }
}

/// Looks up one function in `lib`. `T` must be the function pointer type that matches the C
/// signature of `name` in the libmpv headers.
fn symbol<T: Copy>(lib: &Library, name: &str) -> Result<T, PlayerError> {
    // SAFETY: every call site picks `T` to match the C signature of `name` in client.h. The copied
    // pointer is only called while `lib` stays loaded, which `Api::_lib` guarantees. libloading
    // adds the trailing NUL to the name itself.
    let found = unsafe { lib.get::<T>(name.as_bytes()) }.map_err(|e| {
        PlayerError::Mpv(format!(
            "{DLL_NAME} has no function {name} (is it the right version?): {}",
            with_reason(&e)
        ))
    })?;
    Ok(*found)
}

impl Api {
    fn load(path: &Path) -> Result<Self, PlayerError> {
        if !path.is_file() {
            return Err(PlayerError::LibMpvMissing);
        }
        // SAFETY: loading a DLL runs its start-up code. This is the libmpv build pinned in
        // docs/status/claude-a.md, opened by full path from the program's own folder.
        let lib = unsafe { Library::new(path) }.map_err(|e| {
            PlayerError::Mpv(format!("could not load {}: {}", path.display(), with_reason(&e)))
        })?;
        Ok(Self {
            client_api_version: symbol(&lib, "mpv_client_api_version")?,
            error_string: symbol(&lib, "mpv_error_string")?,
            create: symbol(&lib, "mpv_create")?,
            initialize: symbol(&lib, "mpv_initialize")?,
            terminate_destroy: symbol(&lib, "mpv_terminate_destroy")?,
            set_option_string: symbol(&lib, "mpv_set_option_string")?,
            command_async: symbol(&lib, "mpv_command_async")?,
            set_property_async: symbol(&lib, "mpv_set_property_async")?,
            observe_property: symbol(&lib, "mpv_observe_property")?,
            wait_event: symbol(&lib, "mpv_wait_event")?,
            set_wakeup_callback: symbol(&lib, "mpv_set_wakeup_callback")?,
            stream_add: symbol(&lib, "mpv_stream_cb_add_ro")?,
            render_context_create: symbol(&lib, "mpv_render_context_create")?,
            render_set_update_callback: symbol(&lib, "mpv_render_context_set_update_callback")?,
            render_update: symbol(&lib, "mpv_render_context_update")?,
            render_render: symbol(&lib, "mpv_render_context_render")?,
            render_free: symbol(&lib, "mpv_render_context_free")?,
            _lib: lib,
        })
    }
}

/// One entry of libmpv's `track-list`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackInfo {
    pub(crate) id: i64,
    /// `"audio"`, `"video"` or `"sub"`.
    pub(crate) kind: String,
    pub(crate) lang: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) codec: Option<String>,
    /// Whether this is the track of its kind that is playing now.
    pub(crate) selected: bool,
}

/// A property's value as libmpv reported it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// The property is unavailable (for example, no file is loaded).
    None,
    Flag(bool),
    Int(i64),
    Double(f64),
    Text(String),
    /// The tracks of the loaded file (the `track-list` property).
    Tracks(Vec<TrackInfo>),
    /// The chapters of the loaded file (the `chapter-list` property).
    Chapters(Vec<Chapter>),
    /// The video before any filter (the `video-params` property).
    Video(VideoParams),
    /// Width and height that the whole video is shown at, in pixels of the screen (from the
    /// `osd-dimensions` property). More than the window has if the video is cropped or zoomed.
    Shown(i64, i64),
}

/// The events the player cares about, copied out of libmpv's memory.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    /// A file finished loading.
    FileLoaded,
    /// Playback (re)started: after loading, and after a seek has finished.
    PlaybackRestart,
    /// A file ended; `reason` is one of the `END_FILE_REASON_*` values.
    EndFile { reason: c_int, error: c_int },
    /// The answer to a command sent with [`Mpv::command_async`].
    CommandReply { userdata: u64, error: c_int },
    /// An observed property changed.
    Property { name: String, value: Value },
    /// libmpv is shutting down.
    Shutdown,
}

/// An initialised libmpv instance. The raw handle makes it neither `Send` nor `Sync`.
pub(crate) struct Mpv {
    api: Api,
    handle: *mut MpvHandle,
    /// The boxed egui context the wake-up callback uses; freed after the handle is destroyed.
    wake: *mut egui::Context,
    /// libmpv owns a window inside ours, so destroying it needs care (see
    /// `destroy_while_answering_windows`).
    embedded: bool,
}

/// Where libmpv is expected: next to the running program.
pub(crate) fn dll_next_to_exe() -> Result<PathBuf, PlayerError> {
    let exe = std::env::current_exe()
        .map_err(|e| PlayerError::Mpv(format!("cannot find the program's own folder: {e}")))?;
    let dir = exe
        .parent()
        .ok_or_else(|| PlayerError::Mpv("the program has no folder".to_owned()))?;
    Ok(dir.join(DLL_NAME))
}

/// Where libmpv keeps its compiled shaders, given the user's local application data folder.
/// `None` (no store, as before) if that is unknown or cannot be passed to libmpv.
fn shader_cache_dir(local_app_data: Option<OsString>) -> Option<String> {
    let base = PathBuf::from(local_app_data?);
    if !base.is_absolute() {
        return None;
    }
    base.join("rust-vp").join("shader-cache").into_os_string().into_string().ok()
}

/// Turns text into a C string; text with a NUL byte in it is refused rather than cut short.
fn c_string(text: &str) -> Result<CString, PlayerError> {
    CString::new(text)
        .map_err(|_| PlayerError::Mpv(format!("text for libmpv contains a NUL byte: {text:?}")))
}

/// Called by libmpv, from any thread, when an event or a new video frame is waiting. It only asks
/// egui to repaint, which is safe from any thread; the real work happens on the UI thread.
unsafe extern "C" fn wake_callback(data: *mut c_void) {
    // SAFETY: `data` is the boxed `egui::Context` made in `Mpv::new` or
    // `Mpv::create_render_context`. It is freed only after libmpv can no longer call us.
    let ctx = unsafe { &*(data as *const egui::Context) };
    ctx.request_repaint();
}

/// Hands OpenGL function addresses to libmpv.
struct GlLoader(Arc<GlLoaderFn>);

unsafe extern "C" fn get_proc_address_trampoline(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: `ctx` is the `GlLoader` boxed in `create_render_context`, alive as long as the render
    // context; `name` is a NUL-terminated string that libmpv keeps valid for the call.
    let (loader, name) = unsafe { (&*(ctx as *const GlLoader), CStr::from_ptr(name)) };
    (loader.0)(name).cast_mut()
}

/// Makes films in memory for addresses of its own (see [`Mpv::serve_films`]).
pub(crate) trait FilmMaker {
    /// What the addresses begin with, before `://`.
    const PROTOCOL: &'static str;

    /// The film for an address, or `None` if there is none. Called on a thread of libmpv.
    fn film(address: &str) -> Option<Vec<u8>>;
}

/// Called by libmpv, on one of its own threads, to open an address of `Maker`.
unsafe extern "C" fn open_film<Maker: FilmMaker>(
    _: *mut c_void,
    address: *mut c_char,
    info: *mut RawStreamInfo,
) -> c_int {
    // SAFETY: `address` is a NUL-terminated string that libmpv keeps valid for the call.
    let address = unsafe { CStr::from_ptr(address) };
    let Some(film) = address.to_str().ok().and_then(Maker::film) else {
        return ERROR_LOADING_FAILED;
    };
    // SAFETY: libmpv passes a struct for us to fill in. The cookie is freed in `close_film`, which
    // libmpv calls once, after its last use of the other functions.
    unsafe {
        (*info).cookie = Box::into_raw(Box::new(Cursor::new(film))).cast();
        (*info).read = Some(read_film);
        (*info).seek = Some(seek_film);
        (*info).size = Some(size_of_film);
        (*info).close = Some(close_film);
    }
    0
}

unsafe extern "C" fn read_film(film: *mut c_void, buffer: *mut c_char, len: u64) -> i64 {
    let len = usize::try_from(len).unwrap_or(0);
    // SAFETY: `film` is the cookie from `open_film`, which libmpv uses from one thread at a time;
    // `buffer` has room for `len` bytes and is ours for the call. It is cleared first because it
    // may never have been written to.
    let (film, buffer) = unsafe {
        buffer.write_bytes(0, len);
        let buffer = std::slice::from_raw_parts_mut(buffer.cast::<u8>(), len);
        (&mut *(film as *mut Cursor<Vec<u8>>), buffer)
    };
    film.read(buffer).map_or(-1, |read| read as i64)
}

unsafe extern "C" fn seek_film(film: *mut c_void, to: i64) -> i64 {
    // SAFETY: `film` is the cookie from `open_film`, which libmpv uses from one thread at a time.
    let film = unsafe { &mut *(film as *mut Cursor<Vec<u8>>) };
    let Ok(to) = u64::try_from(to) else {
        return ERROR_GENERIC;
    };
    film.seek(SeekFrom::Start(to)).map_or(ERROR_GENERIC, |at| at as i64)
}

unsafe extern "C" fn size_of_film(film: *mut c_void) -> i64 {
    // SAFETY: `film` is the cookie from `open_film`, which libmpv uses from one thread at a time.
    let film = unsafe { &*(film as *const Cursor<Vec<u8>>) };
    film.get_ref().len() as i64
}

unsafe extern "C" fn close_film(film: *mut c_void) {
    // SAFETY: made by Box::into_raw in `open_film`; libmpv closes a stream exactly once.
    drop(unsafe { Box::from_raw(film as *mut Cursor<Vec<u8>>) });
}

impl Mpv {
    /// Loads libmpv from `dll`, creates an instance and starts it with our options. `repaint` is
    /// asked to repaint whenever libmpv has news, so the UI can drain events in `poll_events`.
    #[cfg_attr(windows, allow(dead_code))] // OpenGL is for the other systems
    pub(crate) fn new(dll: &Path, repaint: &egui::Context) -> Result<Self, PlayerError> {
        Self::start(dll, repaint, REQUIRED_OPTIONS, OPTIONAL_OPTIONS, OBSERVED)
    }

    /// libmpv draws into the window `wid` itself with Direct3D, and decodes without copying frames
    /// (issue 75).
    #[cfg_attr(not(windows), allow(dead_code))] // only Windows has a window for it
    pub(crate) fn new_embedded(
        dll: &Path,
        repaint: &egui::Context,
        wid: i64,
    ) -> Result<Self, PlayerError> {
        // Never unload the library: if libmpv does not stop in time at exit, it is left running.
        std::mem::forget(Api::load(dll)?);
        let wid = wid.to_string();
        let required = [("vo", "gpu"), ("volume-max", "150"), ("wid", wid.as_str())];
        let mut optional = OPTIONAL_OPTIONS.to_vec();
        optional.extend([
            ("gpu-api", "d3d11"),
            ("hwdec", "d3d11va,auto-safe"),
            // The graphics card does the work, whatever this says. Each thread keeps the tables of
            // several pictures for itself, though: 20 MB for a full HD film with the usual four.
            ("hwdec-threads", "1"),
            ("input-cursor", "no"),
            ("cursor-autohide", "no"),
            // For films drawn with `gpu-next` (HDR, see `HDR_OUTPUT` in lib.rs), which would otherwise
            // save pictures of HDR films as HDR: most programs show those pale and grey.
            ("screenshot-tag-colorspace", "no"),
        ]);
        // `config=no` also switches off libmpv's store of compiled shaders, so it would compile
        // them again for the first video after every start, which also costs some 20 MB of memory
        // until the program ends. Give it a folder of our own. libmpv only makes the last folder of
        // the path, so make them all here; if that fails there is no store, which does no harm.
        let shaders = shader_cache_dir(std::env::var_os("LOCALAPPDATA"));
        if let Some(dir) = &shaders {
            let _ = std::fs::create_dir_all(dir);
            optional.push(("gpu-shader-cache-dir", dir));
        }
        let mut mpv = Self::start(dll, repaint, &required, &optional, OBSERVED)?;
        mpv.embedded = true;
        Ok(mpv)
    }

    /// Starts the second, silent instance that draws seek-bar previews. It follows no
    /// properties: the previews only need its load and seek events.
    pub(crate) fn new_for_thumbnails(
        dll: &Path,
        repaint: &egui::Context,
    ) -> Result<Self, PlayerError> {
        Self::start(dll, repaint, THUMBNAIL_REQUIRED_OPTIONS, THUMBNAIL_OPTIONAL_OPTIONS, &[])
    }

    /// Lets this instance open the addresses of `Maker`.
    pub(crate) fn serve_films<Maker: FilmMaker>(&self) -> Result<(), PlayerError> {
        let protocol = c_string(Maker::PROTOCOL)?;
        let open = open_film::<Maker>;
        // SAFETY: `handle` is live and initialised, the name is NUL-terminated and copied by mpv,
        // and `open_film` needs no data of its own.
        let rc = unsafe {
            (self.api.stream_add)(self.handle, protocol.as_ptr(), ptr::null_mut(), open)
        };
        self.check(rc)
    }

    /// An instance for tests against the real libmpv: like the main one, with extra options.
    #[cfg(test)]
    pub(crate) fn new_for_tests(dll: &Path, extra: &[(&str, &str)]) -> Result<Self, PlayerError> {
        let required = [REQUIRED_OPTIONS, extra].concat();
        Self::start(dll, &egui::Context::default(), &required, OPTIONAL_OPTIONS, OBSERVED)
    }

    /// The shared start-up of both kinds of instance.
    fn start(
        dll: &Path,
        repaint: &egui::Context,
        required: &[(&str, &str)],
        optional: &[(&str, &str)],
        observed: &[(&str, c_int)],
    ) -> Result<Self, PlayerError> {
        let api = Api::load(dll)?;

        // SAFETY: a plain call into the loaded library, no arguments.
        let version = unsafe { (api.client_api_version)() };
        if version >> 16 != API_MAJOR {
            return Err(PlayerError::Mpv(format!(
                "{DLL_NAME} speaks client API {}.{}, this program needs {API_MAJOR}.x",
                version >> 16,
                version & 0xffff
            )));
        }

        // SAFETY: a plain call into the loaded library, no arguments.
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err(PlayerError::Mpv("libmpv could not create a player".to_owned()));
        }
        // From here on, dropping `mpv` destroys the handle, whatever fails next.
        let mut mpv = Self {
            api,
            handle,
            wake: ptr::null_mut(),
            embedded: false,
        };

        for (name, value) in required {
            mpv.set_option(name, value)?;
        }
        // For every instance, and required: a file may only be played, never make libmpv open other
        // files or web addresses that it names (a playlist or stream list called `film.mp4`).
        // Subtitles next to the video, and ones added by hand, still load.
        mpv.set_option("access-references", "no")?;
        for (name, value) in optional {
            // Ignored on purpose, see OPTIONAL_OPTIONS.
            let _ = mpv.set_option(name, value);
        }
        for name in UNUSED_SCRIPTS {
            // Not every libmpv has all of them.
            let _ = mpv.set_option(name, "no");
        }

        // SAFETY: `handle` is a live handle from mpv_create that has not been initialised yet.
        let rc = unsafe { (mpv.api.initialize)(mpv.handle) };
        mpv.check(rc)?;

        let wake = Box::into_raw(Box::new(repaint.clone()));
        mpv.wake = wake;
        // SAFETY: the handle is live; `wake` stays allocated until `Mpv::drop` has destroyed the
        // handle, after which libmpv cannot call `wake_callback` any more.
        unsafe { (mpv.api.set_wakeup_callback)(mpv.handle, Some(wake_callback), wake.cast()) };

        for (name, format) in observed {
            mpv.observe(name, *format)?;
        }
        Ok(mpv)
    }

    /// Sets an option. Options only work before initialisation.
    fn set_option(&self, name: &str, value: &str) -> Result<(), PlayerError> {
        let name = c_string(name)?;
        let value = c_string(value)?;
        // SAFETY: `handle` is live, and both strings are NUL-terminated and outlive the call.
        let rc = unsafe { (self.api.set_option_string)(self.handle, name.as_ptr(), value.as_ptr()) };
        self.check(rc)
    }

    /// Starts following a property; changes arrive as [`Event::Property`].
    fn observe(&self, name: &str, format: c_int) -> Result<(), PlayerError> {
        let name = c_string(name)?;
        // SAFETY: `handle` is live and initialised; the name is NUL-terminated and copied by mpv.
        let rc = unsafe { (self.api.observe_property)(self.handle, 0, name.as_ptr(), format) };
        self.check(rc)
    }

    /// Sends a command without waiting. The answer arrives as [`Event::CommandReply`] carrying
    /// `userdata`. Returns an error only if the command could not even be queued.
    pub(crate) fn command_async(&self, userdata: u64, args: &[&str]) -> Result<(), PlayerError> {
        let mut owned = Vec::with_capacity(args.len());
        for arg in args {
            owned.push(c_string(arg)?);
        }
        let mut pointers: Vec<*const c_char> = owned.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(ptr::null());
        // SAFETY: `handle` is live; `pointers` is a NULL-terminated array of NUL-terminated strings
        // that stay alive until the call returns, and mpv copies them before it returns.
        let rc = unsafe { (self.api.command_async)(self.handle, userdata, pointers.as_ptr()) };
        self.check(rc)
    }

    /// Sets a yes/no property without waiting.
    pub(crate) fn set_flag(&self, name: &str, value: bool) -> Result<(), PlayerError> {
        let name = c_string(name)?;
        let mut data = c_int::from(value);
        // SAFETY: `handle` is live; the name is NUL-terminated; for MPV_FORMAT_FLAG `data` points
        // to an int, which mpv copies before the call returns.
        let rc = unsafe {
            (self.api.set_property_async)(
                self.handle,
                0,
                name.as_ptr(),
                FORMAT_FLAG,
                (&raw mut data).cast(),
            )
        };
        self.check(rc)
    }

    /// Sets a number property without waiting.
    pub(crate) fn set_double(&self, name: &str, value: f64) -> Result<(), PlayerError> {
        let name = c_string(name)?;
        let mut data = value;
        // SAFETY: as in `set_flag`, with MPV_FORMAT_DOUBLE and a pointer to a double.
        let rc = unsafe {
            (self.api.set_property_async)(
                self.handle,
                0,
                name.as_ptr(),
                FORMAT_DOUBLE,
                (&raw mut data).cast(),
            )
        };
        self.check(rc)
    }

    /// The next event the player cares about, or `None` when the queue is empty. Never waits.
    pub(crate) fn next_event(&self) -> Option<Event> {
        loop {
            // SAFETY: `handle` is live; with a timeout of 0 this never blocks. The returned struct
            // is never NULL and stays valid until the next wait_event call, so everything we need
            // is copied out of it before the loop goes round again.
            let raw = unsafe { &*(self.api.wait_event)(self.handle, 0.0) };
            match raw.event_id {
                EVENT_NONE => return None,
                EVENT_SHUTDOWN => return Some(Event::Shutdown),
                EVENT_FILE_LOADED => return Some(Event::FileLoaded),
                EVENT_PLAYBACK_RESTART => return Some(Event::PlaybackRestart),
                EVENT_COMMAND_REPLY => {
                    return Some(Event::CommandReply {
                        userdata: raw.reply_userdata,
                        error: raw.error,
                    });
                }
                EVENT_END_FILE => {
                    let (reason, error) = if raw.data.is_null() {
                        (END_FILE_REASON_EOF, 0)
                    } else {
                        // SAFETY: for END_FILE, `data` points to an mpv_event_end_file.
                        let end = unsafe { &*(raw.data as *const RawEndFile) };
                        (end.reason, end.error)
                    };
                    return Some(Event::EndFile { reason, error });
                }
                EVENT_PROPERTY_CHANGE => {
                    // SAFETY: `raw` is a PROPERTY_CHANGE event, valid until the next wait_event.
                    if let Some(event) = unsafe { property_event(raw) } {
                        return Some(event);
                    }
                }
                // Events we do not use (log messages, ticks, seeks, ...): look at the next one.
                _ => {}
            }
        }
    }

    /// mpv's own description of an error code.
    pub(crate) fn error_text(&self, rc: c_int) -> String {
        // SAFETY: mpv_error_string accepts any code and returns a static string.
        let text = unsafe { (self.api.error_string)(rc) };
        if text.is_null() {
            return format!("libmpv error {rc}");
        }
        // SAFETY: `text` is non-null and points to a static NUL-terminated string.
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
        format!("{text} (libmpv error {rc})")
    }

    /// Turns a negative mpv return code into an error with mpv's own description.
    fn check(&self, rc: c_int) -> Result<(), PlayerError> {
        if rc >= 0 {
            Ok(())
        } else {
            Err(PlayerError::Mpv(self.error_text(rc)))
        }
    }

    /// Creates the OpenGL render context that lets libmpv draw into a texture we own. Call it
    /// with eframe's GL context current (that is the case inside the app-creation closure).
    ///
    /// The returned context must be dropped **before** this `Mpv`.
    #[cfg_attr(windows, allow(dead_code))] // OpenGL is for the other systems
    pub(crate) fn create_render_context(
        &self,
        loader: Arc<GlLoaderFn>,
        repaint: egui::Context,
    ) -> Result<RenderContext, PlayerError> {
        let loader = Box::new(GlLoader(loader));
        let mut init = OpenGlInitParams {
            get_proc_address: Some(get_proc_address_trampoline),
            get_proc_address_ctx: (&raw const *loader).cast_mut().cast(),
        };
        let api_type: &CStr = c"opengl";
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr().cast_mut().cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&raw mut init).cast(),
            },
            RenderParam {
                kind: 0,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut RenderContextHandle = ptr::null_mut();
        // SAFETY: `handle` is live and initialised with vo=libmpv; `params` is a list ending with
        // an invalid entry; `api_type`, `init` and `loader` outlive the call (and `loader` outlives
        // the render context, which owns it).
        let rc = unsafe {
            (self.api.render_context_create)(&raw mut context, self.handle, params.as_mut_ptr())
        };
        self.check(rc)?;
        if context.is_null() {
            return Err(PlayerError::Mpv("libmpv returned no render context".to_owned()));
        }

        let repaint = Box::into_raw(Box::new(repaint));
        // SAFETY: `context` is live; `repaint` stays allocated until `RenderContext::drop` has
        // freed the context, after which libmpv cannot call `wake_callback` any more.
        unsafe { (self.api.render_set_update_callback)(context, Some(wake_callback), repaint.cast()) };
        Ok(RenderContext {
            handle: context,
            update: self.api.render_update,
            render: self.api.render_render,
            free: self.api.render_free,
            repaint,
            _loader: Some(loader),
        })
    }

    /// Creates a render context that draws into plain memory (libmpv's software renderer), used
    /// for the seek-bar previews. No OpenGL is involved. As for the OpenGL kind, it must be
    /// dropped **before** this `Mpv`.
    pub(crate) fn create_sw_render_context(
        &self,
        repaint: egui::Context,
    ) -> Result<RenderContext, PlayerError> {
        let api_type: &CStr = c"sw";
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr().cast_mut().cast(),
            },
            RenderParam {
                kind: 0,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut RenderContextHandle = ptr::null_mut();
        // SAFETY: `handle` is live and initialised with vo=libmpv; `params` ends with an invalid
        // entry and `api_type` outlives the call.
        let rc = unsafe {
            (self.api.render_context_create)(&raw mut context, self.handle, params.as_mut_ptr())
        };
        self.check(rc)?;
        if context.is_null() {
            return Err(PlayerError::Mpv("libmpv returned no render context".to_owned()));
        }

        let repaint = Box::into_raw(Box::new(repaint));
        // SAFETY: as in `create_render_context`.
        unsafe { (self.api.render_set_update_callback)(context, Some(wake_callback), repaint.cast()) };
        Ok(RenderContext {
            handle: context,
            update: self.api.render_update,
            render: self.api.render_render,
            free: self.api.render_free,
            repaint,
            _loader: None,
        })
    }
}

/// Reads one PROPERTY_CHANGE event.
///
/// # Safety
/// `raw` must be a `MPV_EVENT_PROPERTY_CHANGE` event that is still valid (that is, no later
/// `mpv_wait_event` call has happened).
unsafe fn property_event(raw: &RawEvent) -> Option<Event> {
    if raw.data.is_null() {
        return None;
    }
    // SAFETY: for PROPERTY_CHANGE, `data` points to an mpv_event_property.
    let property = unsafe { &*(raw.data as *const RawEventProperty) };
    if property.name.is_null() {
        return None;
    }
    // SAFETY: `name` is non-null and NUL-terminated.
    let name = unsafe { CStr::from_ptr(property.name) }.to_string_lossy().into_owned();
    let value = if property.data.is_null() {
        Value::None
    } else {
        // SAFETY (each read below): `data` points to a value of the format named in `format`.
        match property.format {
            // SAFETY: `format` says `data` points to an int.
            FORMAT_FLAG => Value::Flag(unsafe { *(property.data as *const c_int) } != 0),
            // SAFETY: `format` says `data` points to an int64.
            FORMAT_INT64 => Value::Int(unsafe { *(property.data as *const i64) }),
            // SAFETY: `format` says `data` points to a double.
            FORMAT_DOUBLE => Value::Double(unsafe { *(property.data as *const f64) }),
            FORMAT_STRING => {
                // SAFETY: `format` says `data` points to a string pointer.
                let text = unsafe { *(property.data as *const *const c_char) };
                if text.is_null() {
                    Value::None
                } else {
                    // SAFETY: a non-null string from mpv is NUL-terminated.
                    Value::Text(unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned())
                }
            }
            FORMAT_NODE if name == "track-list" => {
                // SAFETY: for MPV_FORMAT_NODE, `data` points to an mpv_node that stays valid
                // until the next wait_event call.
                Value::Tracks(unsafe { parse_track_list(&*(property.data as *const RawNode)) })
            }
            FORMAT_NODE if name == "chapter-list" => {
                // SAFETY: as for "track-list".
                Value::Chapters(unsafe { parse_chapter_list(&*(property.data as *const RawNode)) })
            }
            FORMAT_NODE if name == "video-params" => {
                // SAFETY: as for "track-list".
                Value::Video(unsafe { parse_video_params(&*(property.data as *const RawNode)) })
            }
            FORMAT_NODE if name == "osd-dimensions" => {
                // SAFETY: as for "track-list".
                let (width, height) = unsafe { parse_shown_size(&*(property.data as *const RawNode)) };
                Value::Shown(width, height)
            }
            _ => Value::None,
        }
    };
    Some(Event::Property { name, value })
}

/// Reads libmpv's `track-list` (an array of maps) into plain Rust values. Anything that does not
/// look as expected is skipped rather than trusted.
///
/// # Safety
/// `node` and everything it points to must be valid, as for a node libmpv has just handed over.
unsafe fn parse_track_list(node: &RawNode) -> Vec<TrackInfo> {
    // SAFETY: valid per this function's contract.
    let entries = unsafe { node_items(node) };
    // SAFETY: the entries are nodes of the same tree.
    entries.iter().filter_map(|entry| unsafe { parse_track(entry) }).collect()
}

/// Reads libmpv's `chapter-list` (an array of maps) in the same way.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn parse_chapter_list(node: &RawNode) -> Vec<Chapter> {
    // SAFETY: valid per this function's contract.
    let entries = unsafe { node_items(node) };
    // SAFETY: the entries are nodes of the same tree.
    entries.iter().filter_map(|entry| unsafe { parse_chapter(entry) }).collect()
}

/// The items of an array node; empty if it is not an array.
///
/// # Safety
/// As for [`parse_track_list`]. The result must not outlive the tree.
unsafe fn node_items(node: &RawNode) -> &[RawNode] {
    if node.format != FORMAT_NODE_ARRAY {
        return &[];
    }
    // SAFETY: the format says the union holds a list pointer.
    let list = unsafe { node.value.list };
    if list.is_null() {
        return &[];
    }
    // SAFETY: non-null, and valid per this function's contract.
    let list = unsafe { &*list };
    let count = usize::try_from(list.num).unwrap_or(0);
    if list.values.is_null() || count == 0 {
        return &[];
    }
    // SAFETY: `values` is non-null and holds `num` nodes.
    unsafe { std::slice::from_raw_parts(list.values, count) }
}

/// The keys and values of a map node; empty if it is not a map.
///
/// # Safety
/// As for [`parse_track_list`]. The result must not outlive the tree.
unsafe fn node_fields(node: &RawNode) -> Vec<(Cow<'_, str>, &RawNode)> {
    let mut fields = Vec::new();
    if node.format != FORMAT_NODE_MAP {
        return fields;
    }
    // SAFETY: the format says the union holds a list pointer.
    let map = unsafe { node.value.list };
    if map.is_null() {
        return fields;
    }
    // SAFETY: non-null, and valid per this function's contract.
    let map = unsafe { &*map };
    if map.values.is_null() || map.keys.is_null() {
        return fields;
    }
    for index in 0..usize::try_from(map.num).unwrap_or(0) {
        // SAFETY: `keys` and `values` both hold `num` items.
        let (key, value) = unsafe { (*map.keys.add(index), &*map.values.add(index)) };
        if !key.is_null() {
            // SAFETY: a non-null key is a NUL-terminated string.
            fields.push((unsafe { CStr::from_ptr(key) }.to_string_lossy(), value));
        }
    }
    fields
}

/// Reads one map of `track-list`. Returns `None` if it has no id or no type.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn parse_track(entry: &RawNode) -> Option<TrackInfo> {
    let (mut id, mut kind, mut lang, mut title, mut codec, mut selected) =
        (None, None, None, None, None, false);
    // SAFETY: valid per this function's contract.
    for (key, value) in unsafe { node_fields(entry) } {
        // Each `node_*` call below: `value` is a node of the same tree, valid per this function's
        // contract; the helpers check its `format` before reading any union member.
        match &*key {
            // SAFETY: `value` is a node of the same tree (see above).
            "id" => id = unsafe { node_int(value) },
            // SAFETY: as for "id".
            "type" => kind = unsafe { node_text(value) },
            // SAFETY: as for "id".
            "lang" => lang = unsafe { node_text(value) },
            // SAFETY: as for "id".
            "title" => title = unsafe { node_text(value) },
            // SAFETY: as for "id".
            "codec" => codec = unsafe { node_text(value) },
            // SAFETY: as for "id".
            "selected" => selected = unsafe { node_flag(value) },
            _ => {}
        }
    }
    Some(TrackInfo {
        id: id?,
        kind: kind?,
        lang,
        title,
        codec,
        selected,
    })
}

/// Reads one map of `chapter-list`. Returns `None` if it has no usable start time.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn parse_chapter(entry: &RawNode) -> Option<Chapter> {
    let (mut title, mut start) = (None, None);
    // SAFETY: valid per this function's contract.
    for (key, value) in unsafe { node_fields(entry) } {
        match &*key {
            // SAFETY: `value` is a node of the same tree, valid per this function's contract.
            "title" => title = unsafe { node_text(value) },
            // SAFETY: as for "title".
            "time" => start = unsafe { node_double(value) },
            _ => {}
        }
    }
    let start = start.filter(|seconds| seconds.is_finite())?;
    Some(Chapter {
        title: title.filter(|title| !title.is_empty()),
        start: start.max(0.0),
    })
}

/// Reads libmpv's `video-params` (a map). What is missing stays 0 or empty.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn parse_video_params(node: &RawNode) -> VideoParams {
    let mut video = VideoParams::default();
    let (mut format, mut format_on_card) = (None, None);
    // SAFETY: valid per this function's contract.
    for (key, value) in unsafe { node_fields(node) } {
        let number = match &*key {
            "w" => &mut video.width,
            "h" => &mut video.height,
            "dw" => &mut video.display_width,
            "dh" => &mut video.display_height,
            "rotate" => &mut video.rotate,
            "pixelformat" => {
                // SAFETY: `value` is a node of the same tree, valid per this function's contract.
                format = unsafe { node_text(value) };
                continue;
            }
            "hw-pixelformat" => {
                // SAFETY: as above.
                format_on_card = unsafe { node_text(value) };
                continue;
            }
            "gamma" => {
                // SAFETY: as above.
                video.gamma = unsafe { node_text(value) }.unwrap_or_default();
                continue;
            }
            _ => continue,
        };
        // SAFETY: as above.
        *number = unsafe { node_int(value) }.unwrap_or(0);
    }
    video.format = format_on_card.or(format).unwrap_or_default();
    video
}

/// Reads from libmpv's `osd-dimensions` (a map) how large the video is shown: the window without the
/// margins, which are negative where the video sticks out.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn parse_shown_size(node: &RawNode) -> (i64, i64) {
    let (mut width, mut height) = (0, 0);
    // SAFETY: valid per this function's contract.
    for (key, value) in unsafe { node_fields(node) } {
        // SAFETY: `value` is a node of the same tree, valid per this function's contract.
        let number = unsafe { node_int(value) }.unwrap_or(0);
        match &*key {
            "w" => width += number,
            "ml" | "mr" => width -= number,
            "h" => height += number,
            "mt" | "mb" => height -= number,
            _ => {}
        }
    }
    (width, height)
}

/// The text of a string node, if it is one.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn node_text(node: &RawNode) -> Option<String> {
    if node.format != FORMAT_STRING {
        return None;
    }
    // SAFETY: the format says the union holds a string pointer.
    let text = unsafe { node.value.string };
    if text.is_null() {
        return None;
    }
    // SAFETY: a non-null string from mpv is NUL-terminated.
    Some(unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned())
}

/// The number of an integer node, if it is one.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn node_int(node: &RawNode) -> Option<i64> {
    if node.format == FORMAT_INT64 {
        // SAFETY: the format says the union holds an integer. (An `if`, not `then_some`: that
        // would read the member even when the node holds something else.)
        Some(unsafe { node.value.int64 })
    } else {
        None
    }
}

/// The number of a floating-point node, if it is one.
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn node_double(node: &RawNode) -> Option<f64> {
    if node.format == FORMAT_DOUBLE {
        // SAFETY: the format says the union holds a double.
        Some(unsafe { node.value.double })
    } else {
        None
    }
}

/// The value of a yes/no node; anything else counts as "no".
///
/// # Safety
/// As for [`parse_track_list`].
unsafe fn node_flag(node: &RawNode) -> bool {
    // SAFETY: the format says which union member is set.
    node.format == FORMAT_FLAG && unsafe { node.value.flag } != 0
}

/// Destroys an instance that draws into a window of this thread, on a second thread. While it
/// stops, libmpv sends messages to that window and waits for the answers, so this thread must keep
/// answering them or both would wait forever. `false` if it has not stopped in time.
#[cfg(windows)]
fn destroy_while_answering_windows(
    destroy: TerminateDestroyFn,
    handle: *mut MpvHandle,
) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn PeekMessageW(
            message: *mut u64,
            window: *mut std::ffi::c_void,
            first: u32,
            last: u32,
            remove: u32,
        ) -> i32;
    }
    /// Only deliver messages that another thread is waiting on; leave the queue as it is.
    const PM_QS_SENDMESSAGE: u32 = 0x0040_0000;

    let address = handle as usize;
    let worker = std::thread::spawn(move || {
        // SAFETY: the handle came from mpv_create, is destroyed only here, and libmpv allows
        // this call from any thread.
        unsafe { destroy(address as *mut MpvHandle) };
    });
    let start = std::time::Instant::now();
    // Room for a `MSG` structure, suitably aligned.
    let mut message = [0u64; 8];
    while !worker.is_finished() {
        if start.elapsed() > std::time::Duration::from_secs(3) {
            return false;
        }
        // SAFETY: `message` is large enough for a MSG and is not read.
        unsafe { PeekMessageW(message.as_mut_ptr(), ptr::null_mut(), 0, 0, PM_QS_SENDMESSAGE) };
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    true
}

#[cfg(not(windows))]
fn destroy_while_answering_windows(
    destroy: TerminateDestroyFn,
    handle: *mut MpvHandle,
) -> bool {
    // SAFETY: the handle came from mpv_create and is destroyed exactly once, here.
    unsafe { destroy(handle) };
    true
}
impl Drop for Mpv {
    fn drop(&mut self) {
        if self.embedded {
            if !destroy_while_answering_windows(self.api.terminate_destroy, self.handle) {
                // Still running: what it may still use must not be freed.
                return;
            }
        } else {
            // SAFETY: `handle` came from mpv_create and is destroyed exactly once, here.
            unsafe { (self.api.terminate_destroy)(self.handle) };
        }
        if !self.wake.is_null() {
            // SAFETY: made by Box::into_raw in `new`; libmpv cannot call the wake-up callback any
            // more now that the handle is destroyed.
            drop(unsafe { Box::from_raw(self.wake) });
        }
    }
}

/// libmpv's OpenGL render context: draws video frames into a framebuffer we give it.
pub(crate) struct RenderContext {
    handle: *mut RenderContextHandle,
    update: RenderUpdateFn,
    render: RenderRenderFn,
    free: RenderFreeFn,
    /// The boxed egui context the update callback uses; freed after the context is freed.
    repaint: *mut egui::Context,
    /// Kept alive because libmpv may ask for OpenGL functions through it (`None` for the software
    /// renderer, which needs none).
    _loader: Option<Box<GlLoader>>,
}

// SAFETY: a `RenderContext` is created on the UI thread and only ever used there (egui runs paint
// callbacks on the thread that owns the GL context). The impls are needed because egui's paint
// callback closure must be `Send + Sync`, even though it only holds a `Weak` to this value.
unsafe impl Send for RenderContext {}
// SAFETY: see the `Send` impl above.
unsafe impl Sync for RenderContext {}

impl RenderContext {
    /// Asks libmpv whether a new video frame is ready. Call it once per paint; it also tells
    /// libmpv that the previous frame was taken.
    pub(crate) fn frame_ready(&self) -> bool {
        // SAFETY: `handle` is a live render context, used on its own thread.
        let flags = unsafe { (self.update)(self.handle) };
        flags & RENDER_UPDATE_FRAME != 0
    }

    /// Takes the waiting frame without drawing it; the next draw shows it. libmpv waits up to 0.2 s
    /// for a new frame to be taken before it goes on (and before it says that a seek is done).
    pub(crate) fn take_frame(&self) {
        let mut skip: c_int = 1;
        let mut block: c_int = 0;
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_SKIP_RENDERING,
                data: (&raw mut skip).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&raw mut block).cast(),
            },
            RenderParam {
                kind: 0,
                data: ptr::null_mut(),
            },
        ];
        // SAFETY: `handle` is a live render context used on its own thread; `params` ends with an
        // invalid entry and points at values that outlive the call.
        // The return code is ignored on purpose: nothing is drawn here.
        let _ = unsafe { (self.render)(self.handle, params.as_mut_ptr()) };
    }

    /// Draws the current frame into the framebuffer `fbo` (an OpenGL framebuffer object id) of the
    /// given size. The GL context must be current. `internal_format` is the OpenGL internal format
    /// of its colour texture.
    #[cfg_attr(windows, allow(dead_code))] // OpenGL is for the other systems
    pub(crate) fn render(&self, fbo: c_int, width: c_int, height: c_int, internal_format: c_int) {
        let mut target = OpenGlFbo {
            fbo,
            w: width,
            h: height,
            internal_format,
        };
        // Our framebuffer is a texture that is blitted as it is, so draw the picture upside down
        // in mpv's terms (OpenGL's origin is at the bottom left).
        let mut flip_y: c_int = 1;
        // Never make the UI thread wait for the frame's display time.
        let mut block: c_int = 0;
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut target).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_FLIP_Y,
                data: (&raw mut flip_y).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&raw mut block).cast(),
            },
            RenderParam {
                kind: 0,
                data: ptr::null_mut(),
            },
        ];
        // SAFETY: `handle` is live and used on its own thread with the GL context current;
        // `params` ends with an invalid entry and points at values that outlive the call.
        // The return code is ignored on purpose: a failed frame is simply not drawn.
        let _ = unsafe { (self.render)(self.handle, params.as_mut_ptr()) };
    }

    /// For a software render context: draws the current frame, scaled to `width` x `height`
    /// (black bars if the proportions differ), into `pixels`, a row after row buffer of
    /// `width * height` pixels in libmpv's `rgb0` order: the bytes of each pixel in memory are red,
    /// green, blue and one unused byte. Returns whether it worked.
    ///
    /// `width` should be a multiple of 16, so that each row is a multiple of 64 bytes (libmpv's
    /// fast path); `u32` pixels give the 4-byte alignment it needs.
    pub(crate) fn render_sw(&self, width: c_int, height: c_int, pixels: &mut [u32]) -> bool {
        let (Ok(columns), Ok(rows)) = (usize::try_from(width), usize::try_from(height)) else {
            return false;
        };
        if columns == 0 || rows == 0 || pixels.len() < columns * rows {
            return false;
        }
        let mut size = [width, height];
        let mut stride: usize = columns * 4;
        let format: &CStr = c"rgb0";
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr().cast_mut().cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_SW_STRIDE,
                data: (&raw mut stride).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_SW_POINTER,
                data: pixels.as_mut_ptr().cast(),
            },
            RenderParam {
                kind: 0,
                data: ptr::null_mut(),
            },
        ];
        // SAFETY: `handle` is a live software render context used on its own thread; `size`,
        // `stride` and `pixels` outlive the call; `pixels` holds at least `columns * rows` 4-byte
        // pixels, which is what `size` and `stride` describe, and `u32` is 4-byte aligned.
        let rc = unsafe { (self.render)(self.handle, params.as_mut_ptr()) };
        rc >= 0
    }
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        // SAFETY: `handle` came from mpv_render_context_create and is freed exactly once, here,
        // before the mpv handle is destroyed (see the field order of `Player`).
        unsafe { (self.free)(self.handle) };
        // SAFETY: made by Box::into_raw in `create_render_context`; libmpv cannot call the update
        // callback any more now that the context is freed.
        drop(unsafe { Box::from_raw(self.repaint) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dll_that_cannot_be_loaded_is_reported_with_the_systems_reason() {
        let file = std::env::temp_dir().join(format!("rust-vp-no-library-{}.dll", std::process::id()));
        std::fs::write(&file, "this is not a library").expect("the file is written");
        // The same call as in `Api::load`, to know what the system says here (its words depend on
        // the system and its language).
        // SAFETY: the file is only text, so nothing in it is run.
        let error = unsafe { Library::new(&file) }.expect_err("text is not a library");
        let reason = std::error::Error::source(&error).expect("the system says why").to_string();
        let told = Mpv::new(&file, &egui::Context::default()).err();
        let _ = std::fs::remove_file(&file);

        let Some(PlayerError::Mpv(told)) = told else {
            panic!("expected a player error, got {told:?}");
        };
        assert!(told.contains("could not load"), "{told}");
        assert!(told.ends_with(&format!("({reason})")), "{told}");
    }

    #[test]
    fn a_missing_dll_is_reported_as_libmpv_missing() {
        let dll = Path::new("no-such-folder").join(DLL_NAME);
        let err = Mpv::new(&dll, &egui::Context::default()).err();
        assert_eq!(err, Some(PlayerError::LibMpvMissing));
    }

    #[test]
    fn a_file_that_is_not_a_dll_is_an_error_not_a_crash() {
        let fake = std::env::temp_dir().join(format!("rust-vp-fake-{}.dll", std::process::id()));
        std::fs::write(&fake, b"this is not a dll").expect("write the fake dll");
        let err = Mpv::new(&fake, &egui::Context::default()).err();
        std::fs::remove_file(&fake).expect("remove the fake dll");
        assert!(matches!(err, Some(PlayerError::Mpv(_))), "got {err:?}");
    }

    #[test]
    fn the_shader_store_is_a_folder_of_our_own_or_nothing() {
        let base = std::env::temp_dir();
        let dir = shader_cache_dir(Some(base.clone().into_os_string())).expect("a folder");
        assert_eq!(PathBuf::from(dir), base.join("rust-vp").join("shader-cache"));
        assert_eq!(shader_cache_dir(None), None);
        assert_eq!(shader_cache_dir(Some(OsString::new())), None);
        assert_eq!(shader_cache_dir(Some(OsString::from("relative"))), None);
    }

    #[test]
    fn the_dll_is_looked_up_next_to_the_program() {
        let dll = dll_next_to_exe().expect("the test program has a folder");
        let exe = std::env::current_exe().expect("the test program has a path");
        assert_eq!(dll.file_name().and_then(|n| n.to_str()), Some(DLL_NAME));
        assert_eq!(dll.parent(), exe.parent());
    }

    /// Builds, by hand, the memory libmpv hands over for `track-list`: an array holding one map
    /// `{id: 2, type: "audio", lang: "eng", selected: yes}`, and checks it is read correctly.
    #[test]
    fn a_track_list_node_is_read_into_plain_values() {
        let keys: Vec<CString> = ["id", "type", "lang", "selected"]
            .iter()
            .map(|key| CString::new(*key).expect("no NUL in the key"))
            .collect();
        let mut key_pointers: Vec<*mut c_char> =
            keys.iter().map(|key| key.as_ptr().cast_mut()).collect();
        let kind = CString::new("audio").expect("no NUL");
        let lang = CString::new("eng").expect("no NUL");
        let mut values = vec![
            RawNode { value: RawNodeValue { int64: 2 }, format: FORMAT_INT64 },
            RawNode { value: RawNodeValue { string: kind.as_ptr().cast_mut() }, format: FORMAT_STRING },
            RawNode { value: RawNodeValue { string: lang.as_ptr().cast_mut() }, format: FORMAT_STRING },
            RawNode { value: RawNodeValue { flag: 1 }, format: FORMAT_FLAG },
        ];
        let mut map = RawNodeList {
            num: 4,
            values: values.as_mut_ptr(),
            keys: key_pointers.as_mut_ptr(),
        };
        let mut entries = vec![RawNode {
            value: RawNodeValue { list: &raw mut map },
            format: FORMAT_NODE_MAP,
        }];
        let mut array = RawNodeList {
            num: 1,
            values: entries.as_mut_ptr(),
            keys: ptr::null_mut(),
        };
        let top = RawNode {
            value: RawNodeValue { list: &raw mut array },
            format: FORMAT_NODE_ARRAY,
        };

        // SAFETY: `top` and everything it points to is alive and well-formed, as built above.
        let tracks = unsafe { parse_track_list(&top) };
        assert_eq!(
            tracks,
            vec![TrackInfo {
                id: 2,
                kind: "audio".to_owned(),
                lang: Some("eng".to_owned()),
                title: None,
                codec: None,
                selected: true,
            }]
        );
    }

    #[test]
    fn a_chapter_node_is_read_and_one_without_a_time_is_skipped() {
        let (title, time) = (c"title", c"time");
        let mut keys = [title.as_ptr().cast_mut(), time.as_ptr().cast_mut()];
        let name = c"Opening";
        let mut values = [
            RawNode { value: RawNodeValue { string: name.as_ptr().cast_mut() }, format: FORMAT_STRING },
            RawNode { value: RawNodeValue { double: 12.5 }, format: FORMAT_DOUBLE },
        ];
        let mut map = RawNodeList {
            num: 2,
            values: values.as_mut_ptr(),
            keys: keys.as_mut_ptr(),
        };
        let entry = RawNode { value: RawNodeValue { list: &raw mut map }, format: FORMAT_NODE_MAP };
        // SAFETY: `entry` and everything it points to is alive and well-formed, as built above.
        let chapter = unsafe { parse_chapter(&entry) };
        assert_eq!(chapter, Some(Chapter { title: Some("Opening".to_owned()), start: 12.5 }));

        let mut untimed = RawNodeList {
            num: 1,
            values: values.as_mut_ptr(),
            keys: keys.as_mut_ptr(),
        };
        let entry = RawNode { value: RawNodeValue { list: &raw mut untimed }, format: FORMAT_NODE_MAP };
        // SAFETY: as above.
        assert_eq!(unsafe { parse_chapter(&entry) }, None);
    }

    /// Reads a map of the given entries the way libmpv hands it over.
    fn with_map<T>(entries: &[(&CStr, RawNode)], read: impl FnOnce(&RawNode) -> T) -> T {
        let mut keys: Vec<*mut c_char> = entries.iter().map(|(key, _)| key.as_ptr().cast_mut()).collect();
        let mut values: Vec<RawNode> =
            // SAFETY: a union member of 8 bytes, the size of the union, copied as it is.
            entries.iter().map(|(_, node)| RawNode { value: RawNodeValue { int64: unsafe { node.value.int64 } }, format: node.format }).collect();
        let mut map = RawNodeList {
            num: c_int::try_from(entries.len()).expect("a small map"),
            values: values.as_mut_ptr(),
            keys: keys.as_mut_ptr(),
        };
        read(&RawNode { value: RawNodeValue { list: &raw mut map }, format: FORMAT_NODE_MAP })
    }

    fn number(value: i64) -> RawNode {
        RawNode { value: RawNodeValue { int64: value }, format: FORMAT_INT64 }
    }

    fn text(value: &CStr) -> RawNode {
        // All eight bytes are set: a pointer has that many on the systems we build for.
        RawNode { value: RawNodeValue { string: value.as_ptr().cast_mut() }, format: FORMAT_STRING }
    }

    #[test]
    fn the_video_params_are_read_and_the_format_on_the_card_counts() {
        let entries = [
            (c"pixelformat", text(c"d3d11")),
            (c"hw-pixelformat", text(c"p010")),
            (c"w", number(720)),
            (c"h", number(576)),
            (c"dw", number(1024)),
            (c"dh", number(576)),
            (c"gamma", text(c"pq")),
            (c"rotate", number(90)),
        ];
        // SAFETY: a well-formed map, alive during the call.
        let video = with_map(&entries, |node| unsafe { parse_video_params(node) });
        let expected = VideoParams {
            width: 720,
            height: 576,
            display_width: 1024,
            display_height: 576,
            rotate: 90,
            format: "p010".to_owned(),
            gamma: "pq".to_owned(),
        };
        assert_eq!(video, expected);
        // SAFETY: as above.
        let video = with_map(&entries[..1], |node| unsafe { parse_video_params(node) });
        assert_eq!(video, VideoParams { format: "d3d11".to_owned(), ..VideoParams::default() });
    }

    #[test]
    fn the_shown_size_is_the_window_without_bars_or_with_what_sticks_out() {
        let window = |top, left| {
            [(c"w", number(1600)), (c"h", number(900)), (c"mt", number(top)), (c"mb", number(top)), (c"ml", number(left)), (c"mr", number(left))]
        };
        // SAFETY: a well-formed map, alive during the call.
        assert_eq!(with_map(&window(110, 0), |node| unsafe { parse_shown_size(node) }), (1600, 680));
        // SAFETY: as above.
        assert_eq!(with_map(&window(-450, -800), |node| unsafe { parse_shown_size(node) }), (3200, 1800));
    }

    #[test]
    fn a_node_that_is_not_a_list_gives_no_tracks_or_chapters() {
        let node = RawNode { value: RawNodeValue { flag: 1 }, format: FORMAT_FLAG };
        // SAFETY: a plain flag node, as libmpv would hand over.
        assert!(unsafe { parse_track_list(&node) }.is_empty());
        // SAFETY: as above.
        assert!(unsafe { parse_chapter_list(&node) }.is_empty());
    }

    #[test]
    fn text_with_a_nul_byte_is_refused() {
        assert!(c_string("volume-max").is_ok());
        assert!(matches!(c_string("bad\0text"), Err(PlayerError::Mpv(_))));
    }

    /// Needs the real DLL: set `RUST_VP_TEST_LIBMPV` to its full path and run with `--ignored`.
    #[test]
    #[ignore = "needs libmpv-2.dll; set RUST_VP_TEST_LIBMPV to its path"]
    fn the_real_libmpv_starts_reports_properties_and_stops() {
        let dll = std::env::var_os("RUST_VP_TEST_LIBMPV").expect("RUST_VP_TEST_LIBMPV is set");
        let mpv = Mpv::new(Path::new(&dll), &egui::Context::default()).expect("libmpv starts");
        // libmpv sends the current value of every observed property once, right after start.
        let mut seen = Vec::new();
        for _ in 0..200 {
            while let Some(event) = mpv.next_event() {
                if let Event::Property { name, .. } = event {
                    seen.push(name);
                }
            }
            if seen.iter().any(|name| name == "volume") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(seen.iter().any(|name| name == "volume"), "properties seen: {seen:?}");
        drop(mpv);
    }
}
