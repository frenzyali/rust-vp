# Claude C — status log (newest entry first)

Owned by Claude C. See `docs/WORKFLOW.md` §3.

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
