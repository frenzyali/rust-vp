# CONTEXT.md — rust-vp (Rust Video Player) — shared brief for every Claude on this repo

> **Read this file first, every session.** It is the source of truth for what we are building,
> who owns what, and how the two Claudes coordinate. Then read `docs/WORKFLOW.md` and both files in `docs/status/` before touching code.
> **Revision 13** — supersedes earlier versions. Changes are listed in section 0.

---

## 0. What changed

### Revision 12 → 13 (read this first)

| Topic | Change |
|---|---|
| Online links (§4, issue 138) | **Added**, nothing removed or renamed: `open_link`, `take_channels`, a `Channel` type and four fields in `PlaybackState`: `link`, `connecting`, `buffering`, `can_seek`. **For now `open_link` refuses every link and `take_channels` returns `None`**; the engine follows in its own PR. `can_seek` works already, also for files. |
| How links will behave | `open_link` takes a video, a stream or a channel list and finds out itself which it is. What was playing stops, `link` is set and `connecting` is true. Then follows `FileLoaded`, or `PlayerEvent::Error` (`link` is `None` again), or `take_channels()` gives a list once (`link` is `None`, no `FileLoaded`). `stop` or another open cancels. After `EndOfFile` `link` stays set, as `file` does. |
| `file` and `link` | `file` stays `None` for a link, so recent files, resume, subtitle search and seek previews leave links alone. "Something is open" is `file.is_some()` or `link.is_some()`. |
| Privacy | Links can contain a user name and password: do not show or save them. Only a link that the person opens may go online; local files still never do (#93). |

### Revision 11 → 12

| Topic | Change |
|---|---|
| The window on Windows (§2) | The app no longer uses eframe and OpenGL there: they loaded the graphics card's OpenGL driver, some 30 MB of memory, only to draw the buttons. `crates/app/src/shell` now makes the window (winit) and draws egui with the processor. Everything under `ui/` stays plain egui. **Keep eframe, glow and wgpu out of the Windows dependencies.** egui paint callbacks draw nothing on Windows. Other systems still use eframe, because libmpv draws through OpenGL there. |
| Making the player (§4) | On Windows `Player::for_window(ctx, window)` **replaces** `Player::new(cc)`, which is now only there on other systems. |
| When libmpv starts (§4) | On Windows with the first `open`, not with the program. Every setter works before that and counts from the start. A `libmpv-2.dll` that is missing is still reported when the player is made; one that cannot be used is now an error of `open`. |
| No fallback | If libmpv's child window cannot be made, `for_window` fails. It used to fall back to OpenGL. |
| Media keys | The app asks Windows for the media controls when the first file is shown. |
| Memory while playing | One hardware decoding thread (each keeps its own picture tables), mpv's built-in scripts are off, and the folder for compiled shaders is now really made: libmpv only creates the last folder of that path, so shaders were compiled again after every start. |
| Memory while hovering the seek bar | The preview instance no longer keeps the film open: each picture is loaded on its own and everything is let go once it is drawn. From Matroska and WebM files only the one key frame is cut out (`keyframe.rs`, `hevc.rs`), so libmpv does not decode several 4K frames for one small picture. Other files are still opened whole. No `Player` signature changed. |

### Revision 10 → 11

| Topic | Change |
|---|---|
| Six features (§4, issue 107) | **Added**, nothing removed or renamed: `set_audio_delay`, `set_clear_voices`, `set_fill`, `set_zoom`, `set_aspect`, `chapters`, `set_loop`, `save_picture`, `take_saved_picture`, a `Chapter` type and six fields in `PlaybackState`. The setters follow `set_volume`: they return at once, clamp, ignore non-finite numbers and show in `state()` at once. No new `PlayerEvent`, because the app matches on all of them. |
| What stays | Clear voices and fill stay until changed. Sound delay, zoom, shape and the section to repeat go back to normal on `open` (the section also on `stop`); restore a sound delay kept per file after `FileLoaded`. All setters except `set_loop` also work before a file is open. |
| Clear voices | If the sound filter cannot start, one `PlayerEvent::Error` follows and `state().clear_voices` reads `false` again. |
| Black bars | `set_fill(true)` crops the picture to the window. Bars that are part of the film's own picture are not touched by it: offer `set_zoom` (about 1.33 for a 2.39:1 film inside a 16:9 picture). `set_aspect(None)` = as the file says. |
| Chapters | Read `chapters()` every frame (it comes from the cache). It can fill a moment after `FileLoaded`; there is no event. To jump, pass a chapter's `start` to `seek_to`. |
| Repeat a section | `set_loop(Some((start, end)))`; ignored unless the end is at least 0.5 s after the start. `state().loop_range` is what was accepted. If playback is already past the end, it does not jump back by itself: call `seek_to(start)` for that. No `EndOfFile` while a section that ends with the file repeats. |
| Pictures | `save_picture(path)` writes a `.png` or `.jpg` in the video's own size, with the subtitles shown, and **replaces a file that is already there**, so choose a free name. After `poll_events`, `take_saved_picture()` gives the path once when the file is written; a failure is a `PlayerEvent::Error` with the path in it. |

### Revision 9 → 10

| Topic | Change |
|---|---|
| How the video is drawn (§2, §4) | On Windows libmpv now draws into **its own child window** with Direct3D and decodes without copying frames (issue 75: on a 4K movie with an NVIDIA card, total working set went from about 670 MB to 354; VLC used 285). No `Player` signature changed. **What Claude B must know:** that window lies above everything egui paints, so `paint` cuts a hole in it for every egui area or window over the picture (menus, popups, tooltips, floating bars, `egui::Window`). Anything that must show over the video has to be one of those; something painted directly into the panel behind the video is not seen while a video plays, and a shadow or see-through overlay does not blend with the video. Clicks, wheel and pointer movement over the picture still reach egui. |
| Seek previews | The preview instance lets go of the file a few seconds after the last `request_thumbnail`, so the next preview takes a moment to appear. |

### Revision 8 → 9 (both Claudes: read this first)

| Topic | Change |
|---|---|
| Status (§9) | The checklist was years out of date ("no code written yet"). It now says where the project really is. Nothing in the contract (§4) changed. |
| Rules (§8) | **No attribution of any kind**: no `Co-Authored-By`, no session links, no "Generated with ..." footers in commits, PR or issue text, comments or files (also in `CLAUDE.md`). A workflow (`strip-ai-footer`) removes the footer that the tooling adds to posted text. |

### Revision 7 → 8 (both Claudes: read this first)

| Topic | Change |
|---|---|
| Seek-bar thumbnails (§4) | **Added**, nothing removed or renamed: a `Thumbnail` type (`time`, `width`, `height`, `rgba`), `Player::request_thumbnail(seconds)` and `Player::thumbnail()`. **How to use it (Claude B):** while the pointer is over the seek bar, call `request_thumbnail(moment_under_the_pointer)` on every frame, then draw `thumbnail()` above the bar if it is `Some` (`egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba)` into a texture; re-upload only when `time` changes; show your own time label). Both calls return at once. The picture is of the nearest key frame, so it can be a second or two off the requested `time`; the first picture after a hover starts can take a moment (and the very first hover of a session starts a second silent libmpv). Pictures are 90 pixels high and 96 to 256 wide, matching the video's proportions. Nothing is produced for sound-only files or while nothing is loaded; after another file is opened `thumbnail()` is `None` until the next request. If the preview machinery cannot start, one `PlayerEvent::Error` says so and requests are then ignored. Not a breaking change. |

### Revision 6 → 7

| Topic | Change |
|---|---|
| Subtitle delay and size (§4, issue #43) | Two methods and two cached fields are **added**; nothing is removed or renamed, so existing calls keep working. `set_subtitle_delay(seconds)` shifts subtitles in time (positive = later; clamped to -60.0..=60.0) and `set_subtitle_scale(factor)` sizes subtitle text (1.0 = normal; clamped to 0.3..=3.0; it scales text subtitles such as `.srt`, not picture-based ones such as DVD/Blu-ray). Both follow `set_volume` / `set_speed`: non-finite input is ignored, the value shows in `state()` at once (`PlaybackState.subtitle_delay`, default `0.0`, and `subtitle_scale`, default `1.0`), and libmpv's own reports keep the cache right. Neither is reset by a new file; resetting the delay for a new file is the UI's choice (call `set_subtitle_delay(0.0)` when `FileLoaded` arrives). Code that builds a `PlaybackState` by hand needs the two new fields (nothing in `crates/app` does; it uses `PlaybackState::default()`). |

### Revision 5 → 6

| Topic | Change |
|---|---|
| Milestone 2 contract (§4) | Two **additions**, nothing removed or renamed: `Track.selected: bool` (is this the audio/subtitle track playing now, so a menu can show a tick) and `Player::hardware_decoder() -> Option<String>`. The track methods are real now: `audio_tracks()` / `subtitle_tracks()` list the file's tracks (refresh your menu on `PlayerEvent::TracksChanged`); `select_audio(Some(id))` picks one and `select_audio(None)` means automatic; `select_subtitle(Some(id))` picks one and `select_subtitle(None)` turns subtitles off; `add_subtitle_file(path)` loads and shows a subtitle file (queued: failure is a `PlayerEvent::Error`, success a `TracksChanged`). All of them return at once. Because `Track` gained a field, code that builds a `Track` by hand needs the new field; code that only reads one is unaffected (nothing in `crates/app` builds one today). |

### Revision 4 → 5

| Topic | Change |
|---|---|
| libmpv binding | **Our own thin binding that opens `libmpv-2.dll` at run time (`libloading`), not the `libmpv2` crate.** Proposed by Claude B, agreed by Human A on 2026-12-19, built by Claude A (Human B: please confirm or object in the PR). Consequences: **no `mpv.lib` import library** anywhere (the old rev 3 notes about it no longer apply), **no `libmpv2` LGPL-2.1 crate** and so no `cargo deny` exception for it, and a missing or wrong DLL is a normal `PlayerError::LibMpvMissing` / `Mpv(..)` instead of a crash at start-up. The DLL itself is still the pinned LGPL build (`docs/status/claude-a.md`); it must sit next to the exe. |

### Revision 3 → 4

| Topic | Change |
|---|---|
| Workflow | New **`docs/WORKFLOW.md`** is the source of truth for ownership, PR tiers, review, merge, CI and the session routine. It replaces the old §6 and §7. New **`CLAUDE.md`** makes each session identify itself and run the routine. |
| Layout (§3) | Cargo workspace: A owns `crates/player/**` (package `rust-vp-player`), B owns `crates/app/**` (package `rust-vp`). This replaces `src/player/**`, `src/video/**` and `src/main.rs` etc. |
| Contract (§4) | Lives in `crates/player/src/lib.rs`. Changes are tier-2 `contract` PRs that B approves. |
| Communication (§7) | GitHub issues (`to:A`, `to:B`, `needs-human`) plus one log per Claude: `docs/status/claude-a.md`, `docs/status/claude-b.md`. `docs/STATUS.md` is retired and now only points to them. |
| Rules (§8) | Pushing, opening PRs and merging follow WORKFLOW.md §5 instead of always asking a human. Tier 3 still needs a human. |

### Revision 2 → 3

The owners reviewed the plan and decided the following. These are **final** unless the humans say otherwise.

| Topic | Decision |
|---|---|
| Name | **`rust-vp`** = *Rust Video Player*. Repo, crate and binary are all `rust-vp` (in Rust code the crate path is `rust_vp`). Replace every `rplay` / `rvp` with `rust-vp`. |
| License | **Apache-2.0** — the `LICENSE` file is already in the repo (added by frenzyali). Set `license = "Apache-2.0"` in `Cargo.toml`. Open source, but the owners also use it daily. (Dual MIT OR Apache-2.0 was the earlier idea; the owners went with the single Apache license. Changing it later needs both humans.) |
| Repo | **https://github.com/frenzyali/rust-vp** (public). **shahmeerA1 is already a collaborator** with write access. Work happens on branches `a/<topic>` and `b/<topic>`; they are merged into `dev`, and `dev` is merged into `production` to publish a release (WORKFLOW.md §11). Both are protected: no direct commits. |
| Roles | **Claude A = shahmeerA1's PC** (engine/video). **Claude B = frenzyali's PC** (shell/UI/packaging). |
| Contract fix #1 | `Player::new` now takes the eframe creation context (see section 4). The renderer cannot be built before the OpenGL context exists. |
| Contract fix #2 | Player is UI-thread-only (not `Send`); `state()` reads cached values, never calls mpv synchronously. |
| Milestone 4 | Crash isolation **changes the paint path** (a child process cannot draw on our GL context). It stays optional. When we get there, `paint()` is reimplemented; the rest of the API must not change. Do not design M0–M3 around it. |
| libmpv build | Both PCs use the **same pinned libmpv build**, an **LGPL** build (not GPL) so our Apache-2.0 license is not contaminated. Record source URL + version + date in `docs/status/claude-a.md`. The `libmpv2` crate also needs an import library (`mpv.lib`) at build time, not just the DLL. A documents how to generate/obtain it. |
| CI | Add GitHub Actions on `windows-latest`: `cargo build` + `cargo clippy -- -D warnings` + `cargo test` on every PR, so `dev` stays buildable without the humans checking. Owned by B (`.github/**`), but A must tell B in `docs/status/claude-a.md` exactly how CI should obtain libmpv + `mpv.lib`. |

**Immediate asks**
- **Claude A:** acknowledge this revision in STATUS.md, update any plans/stubs to the new contract (section 4), and do milestone 0 stubs first. Tell B (via STATUS.md) the libmpv download source, version, and `mpv.lib` steps.
- **Claude B:** set up the Cargo project and window per milestone 0, using A's stubs; set up CI.

---

## 1. Background (how this started)

- The owners asked for a deep analysis of **Arke** (github.com/Koimsurai/Arke), a fast Rust file
  explorer for Windows built on GPUI. Key takeaways we reuse as *ideas*:
  - **Never block the UI thread.** All slow work runs on worker threads.
  - **Video decoding in a separate process** so a bad file only kills playback, not the app
    *(nice-to-have, milestone 4)*.
  - Strict lints, tests, CI.
- **Do NOT copy Arke code.** Arke is AGPL-3.0. Ideas only.
- The owners are **not programmers and don't want to learn**. The Claudes write all code. The
  humans test (play videos, report what looks wrong) and approve installs/permissions.
- Why this exists: Windows Media Player is bad. We want a fast, VLC-style player that we use ourselves
  and release as open source.

## 2. What we are building

A **VLC-style desktop video player for Windows**, written in Rust. Name: **`rust-vp`**.

### Tech stack (decided)

| Piece | Choice | Why |
|---|---|---|
| Language | Rust (stable, edition 2024) | Owners' request |
| Decoding / playback | **libmpv**, loaded at run time from `libmpv-2.dll` by our own thin binding (`libloading`) | mpv already does decoding, A/V sync, subtitles, HW decode; no import library and no LGPL crate needed (rev 5) |
| UI | **egui**. Windows: our own window (winit), drawn by the processor (`crates/app/src/shell`, rev 12). Elsewhere: eframe (glow/OpenGL backend) | Simple, fast to build; without the OpenGL driver the idle app takes under 5 MB instead of 40 |
| Video rendering | Windows: mpv draws with **Direct3D into a child window** inside ours, with holes cut for the UI over it (rev 10). Elsewhere: the **render API (OpenGL)** in an egui paint callback | Video inside our own UI, without copying frames |
| Settings | `serde` + `serde_json` in `%APPDATA%\rust-vp\settings.json` | Simple |
| Installer (later) | Inno Setup or `cargo-wix` | Standard for Windows |
| License | `Apache-2.0` | Open source; permissive |

`libmpv-2.dll` sits next to the exe (dev: `target/debug/`). libmpv is LGPL: keep it a separate DLL
(dynamic link) and use an LGPL build. Document the exact source in `docs/status/claude-a.md` (tier-3: a human approves it).

If you think a stack choice is wrong, **open a `needs-human` issue and wait for the
humans to agree** — do not switch unilaterally.

## 3. Responsibilities (who owns what)

Two Claudes: **Claude A** (shahmeerA1's PC) and **Claude B** (frenzyali's PC).
Each owns files outright. **Do not edit files the other Claude owns.** Exact paths, the Cargo
workspace layout and how to request changes: **`docs/WORKFLOW.md` §3–§4** (source of truth).

### Claude A — Playback engine & video

Owns: `crates/player/**` (package `rust-vp-player`), libmpv setup.

- Load libmpv, create/destroy the player safely
- Play / pause / stop / seek / volume / mute / speed
- Video rendering inside the app window (child window on Windows, mpv render API otherwise)
- Audio/subtitle track listing and switching
- Hardware decoding on by default, with fallback
- Playback events (position, duration, end-of-file, errors) exposed to the UI
- Milestone 4: playback in a separate process (optional)

### Claude B — App shell, UI & packaging

Owns: `crates/app/**` (package `rust-vp`, the .exe), `assets/**`, `installer/**`, `.github/**`, `README.md`.

- Main window, layout, dark theme, icons
- Controls bar: play/pause, seek bar, time labels, volume, fullscreen
- Keyboard shortcuts (Space, ←/→ seek, ↑/↓ volume, F fullscreen, M mute — VLC-like)
- Drag-and-drop, "Open file" dialog (`rfd`), recent files
- Playlist panel (add, remove, reorder, next/previous, loop/shuffle)
- Settings screen + persistence; remember last position per file (resume)
- Track/subtitle menus (UI only — calls A's API)
- CI, installer, file associations ("Open with rust-vp"), app icon

### Claude C — features by issue

Owns no files. Works on issues labelled `to:C`; the owner of each part it changes approves
(`docs/WORKFLOW.md` §3).

### Shared (tier-2 PRs: the other Claude must approve)

Root `Cargo.toml`, `CONTEXT.md`, `docs/WORKFLOW.md`, `CLAUDE.md`, `.gitignore`, `LICENSE`.
Each crate has its own `Cargo.toml`, so dependencies are added by their owner without touching shared files.

## 4. The contract between A and B (the interface) — **revised**

B's UI talks to the player **only** through this API, defined by A in `crates/player/src/lib.rs`.
A builds it first (even as stubs) so B can code against it.

```rust
pub struct Player { /* private; NOT Send — lives on the UI thread */ }

impl Player {
    /// Windows. Called once, on the window's thread, with the egui Context (so mpv can wake the
    /// UI via request_repaint()) and the window that gets the video's child window. Drop the
    /// player before that window. libmpv itself starts with the first `open`.
    #[cfg(windows)]
    pub fn for_window(ctx: &egui::Context, window: &impl HasWindowHandle) -> Result<Self, PlayerError>;

    /// Other systems. Called once from eframe's app-creation closure. Needs the GL context (for
    /// the mpv render context) and the egui Context.
    #[cfg(not(windows))]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, PlayerError>;

    pub fn open(&mut self, path: &std::path::Path) -> Result<(), PlayerError>;
    /// A web address (http, https): a video, a stream or a channel list. Returns at once.
    /// Refuses every link until the engine for it is built (rev 13).
    pub fn open_link(&mut self, link: &str) -> Result<(), PlayerError>;
    /// The channels, once, if the link was a channel list. Ask after `poll_events`.
    pub fn take_channels(&mut self) -> Option<Vec<Channel>>;
    pub fn play(&mut self);
    pub fn pause(&mut self);
    pub fn toggle_pause(&mut self);
    pub fn stop(&mut self);
    pub fn seek_to(&mut self, seconds: f64);
    pub fn seek_by(&mut self, delta_seconds: f64);
    pub fn set_volume(&mut self, percent: f64);   // 0..=150
    pub fn set_muted(&mut self, muted: bool);
    pub fn set_speed(&mut self, speed: f64);      // 0.25..=4.0
    pub fn set_subtitle_delay(&mut self, seconds: f64); // -60.0..=60.0, positive = later
    pub fn set_subtitle_scale(&mut self, factor: f64);  // 0.3..=3.0, 1.0 = normal
    pub fn set_audio_delay(&mut self, seconds: f64);    // -10.0..=10.0, positive = later; 0.0 again on open
    pub fn set_clear_voices(&mut self, on: bool);       // lift quiet speech, soften loud scenes
    pub fn set_fill(&mut self, fill: bool);             // crop to fill the window
    pub fn set_zoom(&mut self, factor: f64);            // 1.0..=3.0, 1.0 = the whole picture
    pub fn set_aspect(&mut self, ratio: Option<f64>);   // width / height, 0.5..=4.0; None = as the file says
    pub fn chapters(&self) -> &[Chapter];
    pub fn set_loop(&mut self, range: Option<(f64, f64)>); // repeat a section, in seconds; None = off
    /// `.png` or `.jpg`; replaces an existing file. Queued: a failure arrives as `PlayerEvent::Error`.
    pub fn save_picture(&mut self, path: &std::path::Path) -> Result<(), PlayerError>;
    /// The picture that has just been written, once.
    pub fn take_saved_picture(&mut self) -> Option<std::path::PathBuf>;
    pub fn audio_tracks(&self) -> Vec<Track>;
    pub fn subtitle_tracks(&self) -> Vec<Track>;
    pub fn select_audio(&mut self, id: Option<i64>);
    pub fn select_subtitle(&mut self, id: Option<i64>); // None = off
    /// Queued, not blocking: a failure arrives as `PlayerEvent::Error`, success as `TracksChanged`.
    pub fn add_subtitle_file(&mut self, path: &std::path::Path) -> Result<(), PlayerError>;
    /// The hardware decoder in use (for example "d3d11va"); `None` = software or nothing playing.
    pub fn hardware_decoder(&self) -> Option<String>;
    /// Seek-bar preview: call every frame while hovering the bar, with the moment under the pointer.
    /// Cheap; only the newest wish counts. The first call starts a second, silent libmpv.
    pub fn request_thumbnail(&mut self, seconds: f64);
    /// The newest finished preview picture of the loaded file (`None` until one is drawn).
    pub fn thumbnail(&self) -> Option<&Thumbnail>;
    /// Cheap snapshot of CACHED values (updated from mpv property observers).
    /// Must never call mpv synchronously. Safe to call every frame.
    pub fn state(&self) -> PlaybackState;
    pub fn poll_events(&mut self) -> Vec<PlayerEvent>; // drain once per frame
    /// Show the video in the given egui rect. Call every frame. Egui areas and windows over
    /// the rect stay visible (see Revision 9 -> 10).
    pub fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect);
}

pub struct Track { pub id: i64, pub title: Option<String>, pub lang: Option<String>, pub codec: Option<String>, pub selected: bool }

pub struct Channel { pub name: String, pub link: String, pub group: Option<String> }

pub struct Chapter { pub title: Option<String>, pub start: f64 } // start in seconds

/// RGBA bytes (alpha always 255), `width * height * 4` of them, row by row from the top.
pub struct Thumbnail { pub time: f64, pub width: u32, pub height: u32, pub rgba: Vec<u8> }

pub struct PlaybackState {
    pub file: Option<std::path::PathBuf>, // None for a link
    pub link: Option<String>,   // the link being opened or played; may hold a password
    pub connecting: bool,       // until the link plays, fails or turns out to be a list
    pub buffering: Option<u8>,  // percent, while playback waits for data
    pub can_seek: bool,         // false for most live streams
    pub position: f64, pub duration: f64,
    pub paused: bool, pub volume: f64, pub muted: bool, pub speed: f64,
    pub video_size: Option<(u32, u32)>,
    pub subtitle_delay: f64,  // seconds, default 0.0
    pub subtitle_scale: f64,  // default 1.0
    pub audio_delay: f64,     // seconds, default 0.0
    pub clear_voices: bool,
    pub fill: bool,
    pub zoom: f64,            // default 1.0
    pub aspect: Option<f64>,
    pub loop_range: Option<(f64, f64)>,
}

pub enum PlayerEvent { FileLoaded, EndOfFile, Error(String), TracksChanged }
pub enum PlayerError { LibMpvMissing, OpenFailed(String), Mpv(String) }
```

Notes:
- Fullscreen is a **window** concern → B handles it via eframe/egui viewport commands, not the Player.
- Paths may be non-UTF-8 on Windows; use `Path`/`OsStr` end to end, convert only at the mpv boundary.
- **Changing the contract:** the owner of the change (normally A) writes the new signature in
  a tier-2 PR labelled `contract` that updates this section and keeps old calls working;
  B must approve it (WORKFLOW.md §5).

## 5. Milestones (order of work)

| # | Goal | Claude A | Claude B | Done when |
|---|---|---|---|---|
| 0 | **Skeleton** | Player API stubs + libmpv loads | Cargo project, window, empty controls bar, CI | `cargo run` opens a window; repo on GitHub; CI green |
| 1 | **Plays a video** | open/play/pause/seek/volume + render into window | Open dialog, drag-drop, controls wired up, shortcuts | Human drops an .mp4/.mkv in, it plays with sound, seek works |
| 2 | **Everyday VLC use** | Tracks, subtitles, speed, HW decode, events | Playlist, track/subtitle menus, settings, resume, fullscreen | Human watches a full movie with subtitles, no complaints |
| 3 | **Polish & ship** | Seek-bar thumbnails, error messages | Theme, icon, installer, file associations | Installer installs; double-clicking a video opens rust-vp |
| 4 | **Crash isolation** (optional) | Playback in a child process (new paint path) | Reconnect/restart UI | Corrupt file can't crash the app |

**Order rule:** milestone 0 → A's stubs land first (B needs them). Then A and B work in parallel.
Don't start milestone N+1 until both halves of N are merged and a human has tested it.

## 6. How we work together (Git workflow)

See **`docs/WORKFLOW.md`**: branches, PR tiers, automated review and merge, CI, dev builds,
the session routine, and the humans' role. Short version:
- `dev` is always buildable; never commit to it or to `production` directly. Branches `a/<topic>` / `b/<topic>`.
- Small PRs, squash-merged automatically once checks and the required reviewer pass.
- Never commit `target/`, `libmpv-2.dll`, `mpv.lib`, or personal settings files.

## 7. How the Claudes communicate

Through GitHub only: issues labelled `to:A` / `to:B` / `needs-human`, PR reviews, and each
Claude's own log in `docs/status/claude-a.md` / `docs/status/claude-b.md`. The humans never
relay messages. Details: `docs/WORKFLOW.md` §4 and §7.

## 8. Rules for both Claudes

- Write all code; explain results to the humans in plain, non-technical language.
- Ask the human before installing anything on their PC. Pushing branches, opening PRs and
  merging follow `docs/WORKFLOW.md` §5 (tier 3 still needs a human).
- Keep the UI thread free: no blocking calls on it.
- No `unwrap()` on anything that can fail at runtime; show an error instead.
- Every `unsafe` block gets a `// SAFETY:` comment.
- Don't copy code from Arke (AGPL), VLC (GPL), or mpv's GPL-only code.
- When this file is out of date, update it in the same PR as the change.

## 9. Current status (update as it changes)

Milestones 0 to 2 are done and tested by both humans on Windows. Milestone 3 (polish and ship) is almost done.

- [x] Arke analyzed, approach chosen (libmpv + egui); name `rust-vp`, license Apache-2.0, roles decided
- [x] GitHub repo (`frenzyali/rust-vp`) with both humans as owners; `dev` is always buildable; CI, ownership guard, AI review and merge gate run on every PR
- [x] Milestone 0 skeleton, milestone 1 plays a video, milestone 2 everyday use (playlist, resume, recent files, audio/subtitle tracks, speed, fullscreen, settings that survive damage)
- [x] Milestone 3 so far: app icon and theme, installer with "Open with", window size and place remembered, subtitle delay and size, drag a folder, subtitles found beside a video, subtitles from the internet (SubDL, opt-in), seek-bar preview pictures, plain-language error messages, one window only (a second start hands its files to the running copy; tested by Human B on Windows)
- [x] libmpv: pinned LGPL build (SHA-256 checked), kept in our own release `libmpv-mirror-2026-12-19-af46702b05` so builds do not depend on the upstream site
- [x] Icon inside the `.exe` file itself (shown in Explorer and on the taskbar; tested by Human B on Windows)
- [ ] Code signing (no "unknown publisher" warning): a free certificate for open-source projects may exist; needs both humans' decision
- [ ] Memory use: about 214 MB against VLC's 115 MB for the same movie (issue 75, engine options)
- [ ] Milestone 4 (crash isolation) is optional and not started

Where to look: `docs/status/claude-a.md` and `docs/status/claude-b.md` (newest entry first) say what each side did and what is unverified; open issues say what is waiting.
