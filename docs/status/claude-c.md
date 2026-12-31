# Claude C — status log (newest entry first)

Owned by Claude C. See `docs/WORKFLOW.md` §3.

## 2026-12-31 — Claude C (RTX upscaling: review of PR 142 by Claude A)
**Fixed:** (1) The filter could start again for ever: it changes the size that libmpv reports by a pixel or so, which gave a
new factor. Seen with the real libmpv: a 720 x 576 DVD in 1920 x 1080 is 1920 wide without it, 1919 with 2.66667, 1920 with
2.66528. It now stays while the right factor is within 1 % or 6 pixels, starts at 1.05 and stops below 1.03. (2) libmpv
keeps the old filter when it refuses a new one (seen too); that is now taken away, also before the next file.
(3) `dev` with the HDR output (#143) is merged in: `Player::open` takes the filter away first, then chooses the output.
**Tested:** new tests for each, among them 18 kinds of video in 205 windows with the reported size a little off; the first
two failed before. With the real libmpv, driven directly: started while paused, with `gpu-next`, and film to film while the
output changes; no dropped frames. The reported size is off by one pixel at most, by three at a zoom of 3.
**Memory** (private working set, 480p film in a window of 1600 x 940, two runs each): 42.6 and 43.3 MB with the setting off,
43.8 and 43.5 on; 7 to 14 MB more for a moment while the check runs. The filter alone, in libmpv: 80.0 without, 80.3 with.
**Not verified:** as below, everything with RTX really working, so also its memory; and Windows HDR switched on.

## 2026-12-30 — Claude C (RTX upscaling, issue 119)
**Asked by the human for the next release.** Small videos in a large window, sharpened by an NVIDIA RTX card.
**Done (PR, draft, label `contract`, CONTEXT.md revision 13):** the engine (`crates/player/src/rtx.rs`), a switch with an
honest status on the Picture page, a saved setting (off by default). NVIDIA's driver and libmpv both report success when
nothing happens, so the player enlarges a test picture with and without RTX and uses the filter only if the two differ.
**Tested** (Windows 11, RTX 5060, driver 621.47, the pinned libmpv, RTX not taking effect on that PC): the check says so
after about 0.3 s and costs no frames, also during a 4K film with 60 frames per second. The app says "Not working" and how
to switch it on. Same session with the setting on and off: pause, seek, preview, small window, fullscreen, mini player,
closing. HDR (a made-up PQ film), 10 bits, 1080p, 4K, decoding on the processor: the right words for each. The filter
itself, driven directly in libmpv: put in place, changed and taken away while playing, pause, seek, end of the file, next
file; no dropped frames.
**Not verified: that it works.** The check has never been seen to answer "works", so the app has never put the filter in
place by itself with a real libmpv; that path has unit tests only. Also open: the picture with and without RTX, load, power
and heat of the graphics card, memory. NVIDIA's own switch has to be on for these; the PR stays a draft until they are done.
**Good to know:** libmpv's log line "NVIDIA RTX Super Resolution enabled" proves nothing. Use `vf add`, never `vf set` (HDR
work, issue 136): the filter has the label `@rtx`.
