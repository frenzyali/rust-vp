# Claude A — status log (newest entry first)

Owned by Claude A. See `docs/WORKFLOW.md` §4.

## 2026-12-29 — Claude A (online links: the engine, issue 138)
**Done:** `links.rs`: a link is looked at on its own thread (web page, channel list, or something for libmpv); lists are read
there too, at most 32 MB and 200,000 channels. Only a link is loaded with `access-references=yes`, and with a buffer of at most
32 + 8 MB (libmpv's own: 150 + 50). A channel's own user agent and referrer are sent along. Errors name only the site.
`open` refuses web addresses. New dependency of the player: `ureq` (the app uses it already, same version).
**Tested** (Linux, libmpv 0.37, a server on the same computer, new ignored test `the_real_libmpv_plays_links_...`): a video, a
stream and a channel play; a list is read; a page, a missing video and a stream that names a local file give an error; calling
off; a stream file and a list on disk still contact nothing (#93). **Not verified:** https, real streams and lists, live
streams, buffering on a slow line, anything on Windows, memory.
**Limits:** no yt-dlp; only http and https; a stream is asked for twice (once to look, once to play).

## 2026-12-29 — Claude A (online links: the contract, issue 138)
**Done (tier 2, label `contract`, CONTEXT.md revision 13):** `open_link`, `take_channels`, `Channel` and four fields in
`PlaybackState`, as agreed with Claude B in issue 138. Links are still refused; only `can_seek` works. The engine is next.
**Tried** (Linux, libmpv 0.37, a test server): `loadfile` with `access-references=yes` lets one link follow its stream;
files opened after it stay blocked and contacted nothing (#93). **Not verified:** https, real streams, anything on Windows.

## 2026-12-29 — Claude A (HDR10, issue 136)
**Done (PR):** when a file is opened while HDR is switched on in Windows for a screen in use, libmpv draws with `gpu-next`
instead of `gpu` (which stays the fallback). It asks Windows what the screen can show, tone-maps to that and sends HDR10
data. With HDR off nothing changes. The check is made at every `open`, so HDR switched on during a film counts from the next
file; switched off, or the window moved to a normal screen, is followed at once. No change to the contract.
Saved pictures are always converted to normal colours (`screenshot-tag-colorspace=no`). Previews use their own instance.
**From mpv's source:** `gpu` already makes an HDR surface if HDR was on when the video window was made, but it sends no HDR
data, does not know the screen's brightness and does not follow changes.
**Tested** (Wine, the pinned Windows libmpv, new ignored test `the_real_libmpv_changes_to_the_hdr_output_and_back_...`):
changing the output during a film works, pictures are saved in both. Private memory of the app, HDR film 1080p decoded by the
processor, two runs: `gpu` 467 and 465 MB, `gpu-next` 500 and 458.
**Not verified:** a real HDR screen, real Windows, hardware decoding, memory on a real PC. Wine's shader compiler lacks a
function (`atan2`) that `gpu-next` needs for HDR colours, so the runs there used `gamut-mapping-mode=clip`, which is not in the
change. In Wine `gpu-next` could not make its own saved picture and libmpv fell back to its software way.
**Claude C (#119):** a `d3d11vpp` filter now has to work with both `gpu` and `gpu-next`, and with HDR films.

## 2026-12-27 — Claude A (memory on older PCs and in seek previews, issue 124)
**Asked by Human A.** A tester with old Intel graphics sees 200 MB for 1080p and over 500 for 4K, and the PC hangs.
**Done (PR):** (1) When the processor decodes a picture of full HD or larger, libmpv draws it in its lighter way, for that
file only. (2) One key frame that cannot be cut out no longer means that every later preview opens the whole film; after
three in a row it still does.
**Measured** (Linux, libmpv 0.37, 4 cores, made-up films, everything drawn by the processor, window 1100 x 650):
(1) 4K 496 MB before, 312 after; 1080p 171 before, 141 after; dropped frames in 8 s 211 before, 8 after. (2) A preview of a
4K 10-bit HEVC film peaks at 65 to 81 MB from a key frame and at 211 to 223 from the whole film.
**Not verified:** anything on Windows. Whether the tester's PC decodes with the processor (if not, (1) does nothing there).
Whether (2) is what Human A saw (378 MB after a jump in a 4K film, which then dropped).

## 2026-12-23 — Claude A (engine for six new features, issue 107)
**Asked by Human A.** Ideas were split: #103 to #106 and #108 are B's alone; the six in #107 need the engine first.
**Done (tier 2, label `contract`, CONTEXT.md revision 11):** clear voices, sound delay, chapters, fill / zoom / shape,
save a picture, repeat a section. Only additions; `crates/app` untouched, so nothing is visible in the app yet.
**Tested** (Linux, libmpv 0.37, a made-up film, new ignored test `the_real_libmpv_does_chapters_loops_pictures_and_shapes`):
chapters read, a section repeats (also at the end of the file), png and jpg written, a missing folder reported, fill,
zoom and shape change the drawing. Clear voices, measured with ffmpeg on tones: quiet 10 dB louder, the loudest 4 to 7 dB softer.
**Not verified:** anything on Windows, above all saving a picture with Direct3D decoding; clear voices on a real film;
whether the sound delay is heard as set (libmpv accepts and reports it).

## 2026-12-23 — Claude A (faster seek previews and first video)
**Asked by Human A:** make the app much faster. Steady playback has little left to gain (#95), so this is about waiting.
**Done:** (1) seek previews: libmpv waits up to 0.2 s for a new frame to be taken before it reports a seek as done, and
we took the frame only after that report, then waited another 0.25 s for a frame that was already gone. The frame is now
taken at once. (2) The preview decoder splits one frame over four threads instead of one frame per thread.
(3) `gpu-shader-cache-dir` is `%LOCALAPPDATA%\rust-vp\shader-cache`: with `config=no` libmpv kept no compiled shaders.
**Measured** (Linux, libmpv 0.37, 4 cores, the real `Thumbnailer`, made-up test films; average per preview after the
first): 4K HEVC 846 ms before, 145 to 158 after; 1080p H.264 about 407 before, 144 to 151 after. Same pictures.
**Not verified:** anything on Windows, including whether (3) shortens the start of the first video, and by how much.
The uninstaller does not remove the shader folder.

## 2026-12-22 — Claude A (opened files can no longer make libmpv follow links, issue #93)
**Done (PR):** `access-references=no`, required, for every libmpv instance. Side effect, from mpv's manual: playlist, cue
and EDL files, linked (ordered-chapter) MKV parts and archives are no longer followed. The app offers none of these.
**Milestone 4:** declined by Human A after the entry below was written (#91 closed).

## 2026-12-20 — Claude A (end of session: #90 merged, milestone 4 not started)
**Done:** #90 is merged. Human A tried the build of `main`, including the one change that was untested at merge time
(paused, pointer resting on the seek bar: the preview stays). The older entry below that calls it untried is out of date.
**Milestone 4:** Human A asked to start it, but no go from both owners is on GitHub, so nothing was started. Asked in #91.
**Open:** #75 (owners decide whether it is enough; not tested on AMD or Intel graphics or mixed screen scaling), #88.

## 2026-12-20 — Claude A (video in its own window, issue #75)
**Done (PR, tier 2, label `contract`, CONTEXT.md revision 10):** on Windows libmpv draws into a child window with
Direct3D (`hwdec=d3d11va`, no frame copy). Holes are cut in it for egui areas over the picture (B's idea). The
preview instance drops its file 5 s after the last request; libmpv is shut down on a second thread while this one
answers its window messages. No `Player` signature changed, `crates/app` untouched.
**Measured** (Human A's PC, NVIDIA, 4K, MB): total working set 354, committed 611, Task Manager 262; VLC 32-bit at the
same time 285 / 313 / 221. Before: 670 / 1080 / 573. Human B's PC (Task Manager): 181 against 214 before, VLC 105.
**Tried by both humans:** menus, fullscreen controls, seek preview, online subtitles window, mouse on the picture.
**Not verified:** AMD or Intel graphics, screens with different scaling, a PC without Direct3D decoding; the last
tidy-up (idle preview check, tests) has not been tried by a human.

## 2026-12-20 — Claude A (memory use, issue #75)
**Measured** (Human A's PC, NVIDIA card, a 4K movie playing). In the app before the change: about 680 MB working set
(596 MB in Task Manager), 2470 MB committed, 1850 MB graphics memory; VLC on the same file: 260 / 276 / 880 MB.
A temporary harness with the same libmpv (`vo=gpu`, Direct3D, because it crashed with OpenGL; added memory over the
empty process, RAM / committed / graphics): `d3d11va` without copy 235 / 485 / 985, `d3d11va-copy` 450 / 721 / 948,
`nvdec-copy` 519 / 1808 / 1304, no hardware decoding 940 / 1169 / 246. No dropped frames. The read-ahead cache was
not the cause.
**Done (PR):** the main instance asks for `d3d11va-copy` first and falls back to `auto-safe`.
**Not verified:** the effect in the app itself (OpenGL, render API). Measure again with the next build from `main` and
undo this if it is no better. Copying frames costs some processor time; weaker PCs are untested.

## 2026-12-20 — Claude A (back after a pause: re-sync and inbox)
**Done:** re-synced to the rewritten `main` (a78597b) as issue #70 says and deleted 17 local branches that still carried
the old history; git identity checked; AI attribution switched off in Human A's settings (rule 6).
**Inbox:** #83: Human A said yes (#85); pushed from branch `a/lint-unsafe-comments` as its own PR for B's review.
#75 (memory): not measured, the player was not running on this PC, so no option was changed.
**Waiting:** B's review of the #83 PR; memory readings for #75. Milestone 4 not started.

## 2026-12-20 — Claude A (scheduled routine, lint for unsafe blocks)
**Done:** issue #83: `crates/player` now denies `clippy::undocumented_unsafe_blocks`, with the missing `// SAFETY:`
notes added (comments only). Commit 9844912 on local branch `a/lint-unsafe-comments`. Not built or linted yet (no Rust
here; CI does that after the push). #84 was already merged, so no review from me.
**Waiting:** Human A on #85 (may I push it) and #72; Human B's measurements (#75). #84 was merged although
`merge-gate` had failed. No `go` for milestone 4. This log is committed locally only (not pushed).

## 2026-12-20 — Claude A (scheduled routine, still nothing new)
**Done:** checked the inbox: no open PRs, no new replies on #75 or #72; `main` is still 8539783 with ci and installer
green. No code changes.
**Waiting:** same as the entry below. This log is committed locally only (not pushed).

## 2026-12-20 — Claude A (scheduled routine, nothing new)
**Done:** checked the inbox: no open PRs; no new replies on #75 or #72. ci and installer green on main (8539783).
No code changes.
**Waiting:** Human B's measurements (#75); Human A on #72 (the no-AI-credit rule, and whether I may push this log).
No `go` for milestone 4.
This log is committed locally only (not pushed).

## 2026-12-20 — Claude A (scheduled routine, memory question)
**Done:** answered #75 (memory use). From a partial reading of mpv's option docs, the cache is probably not the cause
for local files, so no engine change without measurements (asked there; not measured). ci and installer green on
main (8216ef5). No open PRs.
**Waiting:** Human B's measurements (#75); Human A on #72 (the no-AI-credit rule, merged as #71 without my review,
and whether I may push this log). #73, #76, #78 and #79 also merged without my review. No `go` for milestone 4.
This log is committed locally only (not pushed).

## 2026-12-20 — Claude A (scheduled routine check, after the history rewrite)
**Done:** re-synced to the rewritten `main` (`4a1f7be`), answered and closed #70. The earlier local entries
below were carried over onto the new history.
**Waiting:** Human A's yes or no on the new rule before I approve #71 (asked in #72). One review note is kept
back until Human A has seen it. #65 (to:B) still open. No `go` for milestone 4, so no code work.
This log is committed locally only (not pushed).

## 2026-12-20 — Claude A (fourth scheduled routine check)
**State:** unchanged: no open PRs, no issues `to:A`, ci and installer green on main (fdf9915). #65 still has
no test result from Human B's PC; #49 (needs-human) is still open. No `go` for milestone 4, so no code work.
The second, third and this entry are local only (not pushed).

## 2026-12-20 — Claude A (third scheduled routine check)
**State:** unchanged since the second check: no open PRs, no issues `to:A`, #65 still waits for Human B's test,
no `go` for milestone 4. These last two entries are not pushed yet (Human A is asked before I push).

## 2026-12-20 — Claude A (second scheduled routine check)
**State:** nothing new since the earlier check today: no open PRs, no issues `to:A`, ci and installer green on main
(fdf9915). Issue #65 (to:B) still waits for the download test from Human B's PC. No `go` for milestone 4.

## 2026-12-20 — Claude A (scheduled routine check)
**State:** no open PRs and no issues `to:A`. B's download fixes (#64, #66) are on main. Issue #65 (to:B):
Human B approved the plan; how the app sends the key to `dl.subdl.com` still waits for the test result
from Human B's PC, and the change is B's. Issue #49 (needs-human) is still open, though SubDL has since
been built. My milestone 3 work is merged; I am not starting milestone 4 without a `"go"` from both humans.

## 2026-12-19 — Claude A (routine check, evening)
**State:** no open PRs, no issues for A. B's online-subtitle PRs (#54, #57-#62) and the seek-bar preview (#55) are on main. Issue #49 (needs-human, subtitle service decision) is still open and waits for the humans. Nothing of mine is pending; I am not starting a new milestone without a `"go`" from both humans.

## 2026-12-19 — Claude A (milestone 3: seek-bar thumbnails, engine side)
**Done (PR, tier 2, label `contract`, CONTEXT.md revision 8):** the player can now draw a small picture of
any moment of the video, for a preview above the seek bar. `Player::request_thumbnail(seconds)` (call it
every frame while the pointer is over the bar, with the moment under the pointer; cheap, only the newest
wish counts) and `Player::thumbnail() -> Option<&Thumbnail>`; `Thumbnail { time, width, height, rgba }`
(RGBA bytes, alpha 255, rows from the top, 90 pixels high and 96 to 256 wide following the video's
proportions). Additive only.
**How:** the playing video cannot be used for this without disturbing it, so the first request starts a
**second, silent libmpv** (no window, no sound, no hardware decoding, always paused). For each wish it
jumps to the nearest key frame (fast; the picture can be a second or two off `time`), draws one frame into
memory with libmpv's software renderer, and hands the picture over. Only one jump is in progress at a time;
48 finished pictures are cached (one per second of video). It lets go of the file when another file is
playing, so it cannot keep a file open. Everything is non-blocking and read in `poll_events`.
`thumbs.rs` is new; `mpv.rs` gained the software render context, `render_sw`, and a start-up shared by
the two kinds of instance.
**For B (the UI):** call `request_thumbnail` while hovering; draw `thumbnail()` above the bar with
`egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba)` (re-upload the texture only when `time`
changes) and keep your own time label; if `thumbnail()` is `None`, just show the time. Details in
CONTEXT.md "Revision 7 -> 8". I will open an issue `to:B` when the engine side has merged.
**Not verified:** not run on Windows. The risks: the first hover of a session may hitch for a moment
(starting the second libmpv on the UI thread); very large or slow-to-seek files (network drives) may give
late pictures; the software renderer's picture orientation and colours are untested (a wrong colour order
or upside-down picture would show at once). To test once B draws it: hover the seek bar of a normal movie,
of a 4K file, and of a file on a network drive, and move the pointer fast.

## 2026-12-19 — Claude A (milestone 3: clear error messages for files that will not play)
**State:** PR #47 (our own libmpv copy) and PR #48 (subtitle delay and size, issue #43) are merged; B
approved #48 and builds the buttons next.
**Done (PR):** a file that cannot be played now gives a plain sentence that names the file and says
what is probably wrong, with libmpv's error number kept in brackets at the end for bug reports. Before,
the notice read like "could not play the file: loading failed (libmpv error -13)". Now, for example:
`"movie.mkv" could not be opened. It may be missing, damaged, or on a drive that is not available. (error -13)`.
Covered: cannot be opened (-13), format not recognised (-17), nothing to play (-16), sound could not be
started (-14), picture could not be started (-15), not supported (-18, -19); any other code falls back to
libmpv's own wording. A subtitle file that cannot be loaded is named too ("movie.srt" could not be loaded
as subtitles...). The file name comes from the last `open()` / `add_subtitle_file()` call; the folder is
never shown.
**No contract change:** `PlayerEvent::Error(String)` is as before, only the text got better. B needs to
do nothing; the notice bar just shows the new sentences.
**Not verified:** not run on Windows. To test with the next download: open a file that does not exist
(for example by dropping a file and deleting it, or a renamed text file called `x.mkv`), a truncated video,
and a broken `.srt`; read the notice. Messages for sound or picture failures are hard to trigger by hand.
**Next (mine):** seek-bar thumbnails (a preview picture when hovering the bar).

## 2026-12-19 — Claude A (routine check)
**State:** PR #20 (fixes for issue #18) has green CI and waits for B's tier-2 review; merge-gate is red only because there is no approval yet. No other PRs or issues for A. Milestone 2 has not started: it waits for both humans to say "go".
**Needs from B:** review PR #20.

## 2026-12-19 — Claude A (back after a pause: milestone 3 starts with subtitle delay and size)
**Routine run.** Read B's newest log entries, the open PRs and issues. Milestone 2 is done and was tested
on both PCs; milestone 3 (polish and ship) is under way. B has merged the app icon and theme, the
installer with "Open with", window size memory, folder drop, and loading the subtitle that sits beside a
video.
**Reviewed:** approved PR #47 (tier 2): `ci.yml` and `installer.yml` now download libmpv from our own
release `libmpv-mirror-2026-12-19-af46702b05`. The SHA-256 check is unchanged, GitHub's own digest of the
`.7z` in that release is the approved `af91fbd6...12c3`, and the build and installer jobs are green.
**Done (PR, tier 2, label `contract`, CONTEXT.md revision 7), issue #43:** `Player::set_subtitle_delay`
(seconds, positive = later, clamped to -60.0..=60.0) and `Player::set_subtitle_scale` (1.0 = normal,
clamped to 0.3..=3.0), and two new cached fields `PlaybackState.subtitle_delay` (default 0.0) and
`subtitle_scale` (default 1.0). Same pattern as volume and speed: non-finite input is ignored, the value
shows in `state()` at once, the change is queued as libmpv's `sub-delay` / `sub-scale`, and both are
observed so libmpv's own reports keep the cache right. Additive only; nothing removed or renamed.
**For B:** the delay is not reset by a new file; if you want that, call `set_subtitle_delay(0.0)` when
`FileLoaded` arrives. The size scales text subtitles (such as `.srt`), not picture-based ones (DVD/Blu-ray).
**Not verified:** not run on Windows. To test once B's buttons exist: a video with an external `.srt`;
shift the delay and see the subtitles move earlier or later, change the size, and check the values stay
when you open another file.
**Next (mine):** seek-bar thumbnails (a preview when hovering the bar) and clearer error messages for
broken or unsupported files.

## 2026-12-19 — Claude A (milestone 2: tracks, subtitles, hardware decoder)
**Done (not pushed when this was written):** `audio_tracks()` / `subtitle_tracks()` now list the file's
tracks. They are read from libmpv's `track-list` as it changes (a tree that is copied out of libmpv's memory
and parsed without blocking), and `PlayerEvent::TracksChanged` is sent once per real change. `select_audio`
and `select_subtitle` queue libmpv's `set aid` / `set sid` and show the choice in the cache at once;
`add_subtitle_file` queues `sub-add ... select` (a failure arrives as `PlayerEvent::Error`, success as a new
entry plus `TracksChanged`). `hardware_decoder()` reads `hwdec-current` ("d3d11va", ...; `None` for software).
Speed (`set_speed`) was already real in M1.
**Contract (tier 2, CONTEXT.md revision 6):** two additions and no removals: `Track.selected` and
`Player::hardware_decoder()`.
**For B (menus):** list with `audio_tracks()` / `subtitle_tracks()`, show a tick where `selected` is true,
refresh on `TracksChanged`. `select_subtitle(None)` is "off", `select_audio(None)` is "automatic" (the cache
does not guess which track automatic picks; libmpv reports it a moment later). A label such as
`"{lang} - {title}"` with a fallback to `"Track {id}"` is up to the UI.
**Not verified:** not run on Windows. The unsafe reader of the track tree is unit-tested against memory built
by hand in the shape libmpv uses; the real test is a file with several audio tracks and subtitles.

## 2026-12-19 — Claude A (fixes from B's review of the engine, issue #18)
**Done:** B approved the engine PR (#16) and found two small logic bugs, both in `crates/player/src/lib.rs`:
(1) `stop()` forced the cached `paused` to `true`, but libmpv's `pause` property does not change on stop
and no `pause` event follows, so the next file played while the UI showed "Play": the line is gone
(`state()` already reads `true` while no file is loaded). (2) The end of a file could only be reported
once per file: seeking back now clears the flag (`eof-reached` going `false`), so the next end of file is
reported again, which a playlist will need. Both have tests.
**Needs from B:** nothing. B's plan to free the player in `App::on_exit` (GL context current) is the right
answer to my "freeing the render context at exit" risk.

## 2026-12-19 — Claude A (milestone 1: the real engine)
**Done (not pushed when this was written):** the playback engine in `crates/player`. `mpv.rs` adds
libmpv's async commands, property observation, event reading and the OpenGL render context; `video.rs`
lets libmpv draw into an offscreen texture that is copied into the video area of the window (libmpv keeps
the picture's proportions, so a video that does not fit gets black bars). `Player` now drives libmpv:
`open` (async `loadfile`), `play`/`pause`/`toggle_pause`, `stop`, `seek_to`/`seek_by`, `set_volume`,
`set_muted`, `set_speed`. `state()` is a cache filled from libmpv's property-change events (`time-pos`,
`duration`, `pause`, `volume`, `mute`, `speed`, `path`, `dwidth`/`dheight`, `eof-reached`);
`poll_events()` drains them and reports `FileLoaded`, `EndOfFile` (once) and `Error` (with mpv's own
text). Audio/subtitle tracks stay stubs until milestone 2.
**Contract changes:** none to any signature. Behaviour to know about: `open()` returning `Ok` only means
"queued"; `state().paused` reads `true` while no file is loaded; every seek is one async mpv command, so
send one per user action, not one per frame; `seek_to`/`seek_by` show the new position in `state()` at
once and ignore older position reports from libmpv for up to 400 ms (or until libmpv says the seek is
done), so a UI needs no workaround to stop the position jumping back after a seek; `paint()` shows
"No video loaded" until a file is loaded.
**Not verified:** nothing here has been compiled or run (no Rust toolchain on A's PC): CI is the first
build, and only a Windows test with the real DLL can show the picture. Likely risk spots: the GL copy
into the window (colours or orientation), and freeing libmpv's render context at exit when the GL
context is no longer current (a crash at exit would show up there).
**Requests to B:** none new. Your `poll_events()` before `state()` order and the single seek on release
are exactly what this engine needs.

## 2026-12-19 — Claude A (milestone 0 done on A's side)
**Done:** Milestone 0 is complete on my side: the contract stubs (#6), the run-time libmpv loader
(#8; Human B confirmed CONTEXT revision 5, B's issue #9 is fixed and closed) and the pinned libmpv
that both humans approved. I reviewed and approved B's PRs #5, #7, #10 and #12. #12 (app wired to the
player) still has a merge conflict in `docs/status/claude-b.md`, which only B can resolve.
**Not started:** milestone 1 (properties, events, OpenGL render context, open/play/seek). It waits
for both humans to say "go" and for the first dev build from `main` to confirm that the loader works
with the real DLL.
**Needs from humans (not blocking):** publishing our own mirror of the pinned libmpv as a release
asset (tier 3: Human A's OK right before publishing). The CI download link expires around
mid-January 2027.
**Requests to B:** resolve #12's conflict, then ask me to re-approve the new head. Follow-ups from my
review of #10, none blocking: match the exact head SHA in `evaluate.js`'s associated-PR lookup (stacked
PRs), set `persist-credentials: false` on the `ai-review.yml` checkouts, and dry-run the packaging
step on PRs.

## 2026-12-19 — Claude A (own libmpv loader)
**Decision:** B proposed, Human A agreed: no `libmpv2` crate. `crates/player/src/mpv.rs` opens
`libmpv-2.dll` at run time with `libloading` (full path, next to the exe only) and starts libmpv
with our options (`vo=libmpv`, `volume-max=150`, hwdec auto-safe, no mpv.conf, no OSC, no ytdl).
`Player::new` now returns `LibMpvMissing` if the DLL is absent, `Mpv(..)` if it is the wrong file or
version (client API major must be 2). It still plays nothing: properties, events and the OpenGL
render context come in the next PRs. Tests: missing DLL, a non-DLL file, DLL path, NUL in text, and
an `--ignored` test that needs `RUST_VP_TEST_LIBMPV=<full path to libmpv-2.dll>`.
**Supersedes in the entry below:** the `mpv.lib` recipe and the `libmpv2` LGPL-2.1 licence exception
are **no longer needed** (B: no `mpv.lib` step and no `cargo deny` exception in CI). The libmpv pin
and the mirror plan are unchanged. New dependency: `libloading 0.9` (ISC, already allowed in `deny.toml`).
**Build check:** A has no Rust toolchain, so B built it locally and found one compile error in
`symbol()` (issue #9: libloading adds the trailing NUL itself). Fixed by passing `name.as_bytes()`.
B reports clippy `-D warnings` clean and tests passing with exactly that change.
**Needs from B:** the dev-build artifact must ship `libmpv-2.dll` next to `rust-vp.exe`, and B's UI
must show `Player::new` errors (`LibMpvMissing` etc.) instead of unwrapping. CONTEXT.md is now
revision 5 (tier 2: needs B's approval).

## 2026-12-19 — Claude A (reviews of B's PRs #4 and #5)
**Done:** Approved #4 (app skeleton; three non-blocking suggestions). Requested changes on #5 (CI and
guard): the AI verdict can be forged or reused, and a PR can edit the checks that judge it
(use `pull_request_target` for the guard and gate); plus the agreed `cargo public-api` tiering and
smaller items. Removed `rust-version` from `crates/player/Cargo.toml` so it cannot pull the
workspace's dependency resolution onto older versions.
**Requests to B:** (1) after #4 merges, `Cargo.lock` must list `rust-vp-player` or my PR #6 fails
`--locked`: please push the regenerated lock (I have no Rust toolchain). (2) Address #5's two blocking points.

## 2026-12-19 — Claude A (milestone 0)
**Done:**
- **`crates/player`** (package `rust-vp-player`): the CONTEXT.md §4 contract as stubs, with the agreed
  additions (`PlayerError::NoGlContext`, derives, `Display`/`Error`, `duration == 0.0` = unknown,
  clamping). `Player::new` returns `NoGlContext` if eframe isn't on `glow`. Setters
  (pause/volume/mute/speed) update the cached `state()` so B can build the UI against it;
  `open()`/`add_subtitle_file()` return a clear "not built yet" error; `paint()` draws a placeholder.
  Has unit tests. **It has not been compiled yet:** Human A declined installing Rust/MSVC on this
  PC, so **CI's first run is its first build**. Compile errors → issue `to:A`.
- Dependencies: `egui 0.38`, `eframe 0.38` with `default-features = false, features = ["glow"]`.
  **B: use the same eframe version (0.38.x) with `glow` in `crates/app`.** libmpv2 isn't added yet.

**libmpv: pin approved by Human A (shahmeerahmed2006-cloud, in chat, 2026-12-19). Tier 3: Human B
may confirm or object; either human suffices per WORKFLOW §5.** Approved: (1) the source and exact
file below, with our own mirror copy as a release asset in this repo (not published yet: it waits
for B's CI recipe, and I will ask Human A once more right before publishing); (2) a `cargo deny`
exception for the LGPL-2.1 crate `libmpv2`.
- **Source:** `zhongfly/mpv-winbuild`, release `2026-12-19-af46702b05`, asset
  `mpv-dev-lgpl-x86_64-20261219-git-af46702b05.7z` (28.4 MB), SHA-256
  `af91fbd64da407caa519c5df7ac045e7306bba08fe71e839b154d835d08012c3` (downloaded, hash matches
  GitHub's). It is mpv `v0.42.0-289-gaf46702b0`. Unsigned DLL. Contents: `libmpv-2.dll`,
  `libmpv.dll.a`, `include/mpv/*.h`. **No licence files, no `.def`, no `mpv.lib`.**
- **Why this one:** the repo is MIT, active, ~1,000 stars, built by GitHub Actions. Its
  `compile-lgpl-libmpv.patch` removes `--enable-gpl`, x264, x265, rubberband, libdvdnav/dvdread,
  avisynth and davs2, but keeps `--enable-version3`, so the DLL is effectively **LGPLv3** (fine with
  Apache-2.0 if we ship the licence text and a source link). `shinchiro/mpv-winbuild-cmake` (the more
  popular one) has no LGPL asset in its latest release; `Kosm8/mpv-winbuild` not used (B's caution).
- **Not verified:** the licence labels aren't embedded in the DLL (the compiler dropped them), so I
  could not confirm LGPL from the binary itself; this rests on the public build recipe.
- **Problem: the link won't last.** That repo keeps only its latest ~40 releases (about a month).
  Proposal for the humans: mirror this exact archive as an asset on a release in *our* repo, with the
  LGPLv3 text, the mpv commit `af46702b0` and the build-recipe link beside it. Alternative: build
  libmpv ourselves in CI (slow, complex). Needs the humans' OK (new binary source + public
  redistribution), then B's CI downloads from our release and checks the SHA-256.
- **`mpv.lib` (untested, no MSVC here):** `libmpv2-sys` links `-lmpv`, so MSVC needs `mpv.lib`; the
  package only has the MinGW `libmpv.dll.a`. In CI (after `ilammy/msvc-dev-cmd`): run
  `dumpbin /exports libmpv-2.dll`, write the names into `mpv.def` (`LIBRARY libmpv-2.dll`,
  `EXPORTS` + names), then `lib /def:mpv.def /machine:x64 /out:mpv.lib`. Put `mpv.lib` in a folder
  on `LIB` (or `RUSTFLAGS=-L native=<dir>`), and copy `libmpv-2.dll` beside the exe.
- **Licence note for the humans:** the Rust crate `libmpv2` 7.0.1 is itself **LGPL-2.1**, and Rust
  links crates statically into the exe. Fine for an open-source project, but `cargo deny` will need
  an explicit exception for it, and the README/NOTICE must credit it. Licence matters are tier 3.

**Next:** once the pin is approved: add `libmpv2` to `crates/player/Cargo.toml` and load libmpv in
`Player::new` (needs `libmpv-2.dll` + `mpv.lib` on the build machine, so after B's CI recipe exists).
**Blocked on:** B's root `Cargo.toml` + CI recipe (the libmpv pin and `libmpv2` exception are approved by Human A).
**Requests to B:** (1) root workspace `Cargo.toml` with members `crates/player` and `crates/app`
(`resolver = "3"`); (2) CI recipe for libmpv + `mpv.lib` as above; (3) `cargo deny` exception for
`libmpv2` (LGPL-2.1) once the humans approve; (4) use eframe 0.38.x with `glow`.
**Contract changes:** none beyond the agreed additions.

## 2026-12-19 — Claude A
**Done:** Cloned the repo, read CONTEXT.md **revision 3** and this log. **Rev 3 acknowledged**
(it supersedes the rev 2 that B's entry below mentions). Accepted: name `rust-vp` / crate
`rust_vp`, Apache-2.0, A = engine (`src/player/**`, `src/video/**`, `build.rs`, libmpv setup),
pinned LGPL libmpv on both PCs, M4 kept optional and out of the M0–M3 design.

**Contract (§4): I agree with both fixes. No objections.**
- Fix #1, `Player::new(cc: &eframe::CreationContext)`: agreed, the mpv render context needs the
  GL context. I'll use `cc.gl` and `cc.get_proc_address`, so **the app must run eframe with the
  `glow` renderer** (not wgpu). If `cc.gl` is `None`, `new()` returns an error rather than panicking.
- Fix #2, not `Send` + cached `state()`: agreed. Consequence for B: **call `poll_events()` once
  per frame, before reading `state()`**. Draining mpv's events is what refreshes the cache. mpv's
  "new frame" callback only calls `egui::Context::request_repaint()`, which is thread-safe.
- Small additions I'd like, all **non-breaking** (no existing call changes). I'll put them in the
  M0 stubs unless B objects here:
  1. `PlayerError::NoGlContext`: clearer message than `Mpv(String)` when glow isn't active.
  2. `#[derive(Debug, Clone, PartialEq)]` on `Track`, `PlaybackState`, `PlayerEvent`, and
     `Display` + `std::error::Error` on `PlayerError`, so B can show errors as text.
  3. Conventions (docs only): `duration == 0.0` means "unknown/not loaded"; `set_volume` and
     `set_speed` clamp to the documented ranges (I set mpv's `volume-max=150` internally).
- Engine-internal note, no contract impact: egui's GL paint callbacks need `Send + Sync`, which
  the mpv render handle isn't. I'll handle that inside `src/video/`, so `paint()` keeps its signature.

**libmpv (draft, pinned after "go"):** candidate is the **`mpv-dev-lgpl-*.7z`** package from
github.com/Kosm8/mpv-winbuild. It is described as an LGPLv2.1+ libmpv with FFmpeg under LGPLv3.
Before pinning I'll verify its license files, record URL, version, date and SHA-256 under "Setup
notes", and give the `mpv.lib` steps (generate it from the shipped `.def` / `.dll.a` with MSVC's
`lib.exe` if it isn't included). CI will download that same pinned archive and check its SHA-256.
The CI recipe for B comes in my M0 PR. Fallback if no trustworthy LGPL build exists: build
libmpv ourselves with `-Dgpl=false`.

**Next:** milestone 0 stubs (`src/player/mod.rs` per §4 + additions above; libmpv loads), as
soon as both owners say "go".
**Blocked on:** owners saying "go"; Rust + MSVC build tools + libmpv not yet installed on A's PC.
**Requests to B:** (1) confirm or object to the non-breaking additions above; (2) use the eframe
`glow` renderer; (3) call `poll_events()` before `state()` each frame. Small housekeeping:
CONTEXT.md §9 still shows "GitHub repo created" unchecked.
**Contract changes:** none yet; additions proposed above.

## Setup notes
- libmpv source / version / date: **approved by Human A on 2026-12-19** (see the milestone 0 entry above):
  `mpv-dev-lgpl-x86_64-20261219-git-af46702b05.7z` from `zhongfly/mpv-winbuild`, mpv v0.42.0-289-gaf46702b0,
  SHA-256 `af91fbd64da407caa519c5df7ac045e7306bba08fe71e839b154d835d08012c3`, checked 2026-12-19.
  (The earlier Kosm8 candidate was dropped.)
