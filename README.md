<div align="center">

<img src="assets/icon/rust-vp.png" alt="rust-vp icon" width="112">

# rust-vp

**A clean, VLC-style video player for Windows, written in Rust.**
Plays nearly everything, remembers where you stopped, and keeps out of your way.

[![Build](https://github.com/frenzyali/rust-vp/actions/workflows/ci.yml/badge.svg)](https://github.com/frenzyali/rust-vp/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-0078D4.svg)

[Install](#-install) · [Use it](#-use-it) · [Subtitles](#-subtitles) · [Privacy](#-privacy) · [Build it](#-build-it-yourself) · [Code signing](#-code-signing-policy)

</div>

---

<div align="center">

<img src="assets/screenshots/tour.gif" alt="Animated tour of rust-vp: subtitles, playback speed, playlist" width="860">

</div>

**Click to look closer:**

<details>
<summary><b>▶️ The player</b></summary>
<br>

![rust-vp playing a video with subtitles and the playlist open](assets/screenshots/player.png)
</details>

<details>
<summary><b>💬 Subtitle menu</b></summary>
<br>

![The Subtitles menu with tracks, delay and size controls](assets/screenshots/subtitles.png)
</details>

<details>
<summary><b>⏩ Playback speed</b></summary>
<br>

![The speed menu, from 0.25x to 4x](assets/screenshots/speed.png)
</details>

<details>
<summary><b>📃 Playlist</b></summary>
<br>

![Three videos in the playlist, the second one playing](assets/screenshots/playlist.png)
</details>

<details>
<summary><b>🌙 Just the video</b></summary>
<br>

![The player with the playlist hidden](assets/screenshots/clean-view.png)
</details>

---

## Why rust-vp

- **Native and focused.** A small native program: no browser engine inside, one window, a simple set of controls.
- **Plays almost anything.** Video and audio decoding is done by [libmpv](https://mpv.io), with hardware decoding where your PC has it.
- **Picks up where you left off.** Reopen a movie and it resumes at the same place.
- **Subtitles done right.** Loads `movie.srt` by itself, lets you shift the timing and size, and can search the internet for you (only when you ask).
- **No ads, no accounts, no tracking.** Nothing is sent anywhere unless you use the online subtitle search or ask to hear about new versions ([details](#-privacy)).
- **Open source** under the Apache-2.0 license.

## 📥 Install

1. Download **[`rust-vp-setup.exe`](https://github.com/frenzyali/rust-vp/releases/latest/download/rust-vp-setup.exe)** from the [latest release](https://github.com/frenzyali/rust-vp/releases/latest) and run it ([code signing policy](#-code-signing-policy)). It installs for your user only, so **no administrator rights are needed**.
2. It adds a Start menu entry (and a desktop shortcut if you tick the box) and lists rust-vp in the **Open with** menu of video and audio files.
3. To make it your default player: right-click a video, *Open with* → *Choose another app* → rust-vp → *Always* (or *Settings → Apps → Default apps*). Windows does not let an installer do that silently.

Uninstall from *Settings → Apps*; your settings file is left alone.

**Portable (no install):** download `rust-vp-portable.zip` from the same release page, unpack it and run `rust-vp.exe`. Settings stay in the `data` folder beside it. To update, unpack the new zip over the old folder. It does not appear in *Open with* by itself. (Available from the release after 0.2.0.)

> **Windows may say "unknown publisher"** the first time, because the program is not code-signed yet. See the [code signing policy](#-code-signing-policy).

## ▶️ Use it

Open files with **Open** (or `Ctrl+O`), **drag them onto the window** (a whole folder works too), or give them on the command line, which is also what Windows "Open with" does. Several files make a playlist. A single episode is followed by the next one in its folder when their names match up to the first number (switch it with **Next in folder**). **Sleep** pauses after 15 to 90 minutes, or at the end of the file. Starting rust-vp again, for example by opening another video from Explorer, uses the window that is already open.

<details>
<summary><b>⌨️ Keyboard shortcuts</b></summary>

| Key | Does |
|---|---|
| `Space` | tap: pause / play; hold: double speed until you let go |
| `←` `→` | skip 5 s back / forward (hold `Shift` for 30 s) |
| `↑` `↓` | volume ± 5 % |
| `M` | mute |
| `F`, `Esc` | fullscreen, leave fullscreen |
| `T` | mini player: a small window that stays on top (again, or `Esc`, to go back) |
| `N`, `P` | next, previous file |
| `G`, `H` | subtitles 0.1 s earlier / later (hold `Shift` for 1 s) |
| `[` `]` `=` | slower, faster, normal speed |
| `Page Up`, `Page Down` | previous, next chapter |
| `A`, `Z` | step through picture shapes (fill the screen, 16:9, 4:3, 2.35:1) for this file, zoom |
| `C` | save the current picture as a file in `Pictures\rust-vp` |
| `B` | repeat a section: press at its start, at its end, and once more to stop |
| `L` | show / hide the playlist |
| `S`, `R` | shuffle, cycle repeat (off / all / one) |
| `Ctrl+O`, `Ctrl+A` | open files, add files to the playlist |

Point at the seek bar to see a small picture of that moment.
</details>

<details>
<summary><b>💾 What it remembers, and where</b></summary>

Volume, mute, playback speed, subtitle size, clear voices, fill the screen (when ticked in the Picture menu), shuffle, repeat, window size and place, the last 10 files you opened, and where you stopped in each file (together with its subtitle and sound timing, if you shifted them) are stored in `%APPDATA%\rust-vp\settings.json`. **That file contains the full paths of those files.** *Recent → Clear history* forgets the recent files and the positions. If the settings file is damaged it is kept as `settings.json.bad` and the app starts with defaults; it is never overwritten.
</details>

## 💬 Subtitles

- The **Audio** and **Subtitles** menus switch tracks.
- A subtitle file with the same name as the video (`movie.srt`) is loaded automatically, also for the videos of a dropped folder. You can also drop a subtitle file on the window.
- Subtitles too early or too late? The Subtitles menu has **−5 s … +5 s** buttons and a size control; `G` / `H` nudge by a tenth of a second.
- **Find subtitles online…** (in the Subtitles menu) searches [SubDL](https://subdl.com), saves the one you choose next to the video (for example `movie.EN.srt`) and loads it. An existing file is never overwritten. It needs your own SubDL key (from your account on subdl.com), which you paste in once; it is kept in your settings file. The search is **off until you agree** to a short note the first time.

## 🔒 Privacy

- **No telemetry, no accounts, no ads.** The program does not "phone home".
- Only two things ever use the internet, and only if you ask: *Find subtitles online…* and new versions (the check and *Update now*). *Find subtitles online…* sends the **file name** of the video (not the video), the language you picked, and your internet address (as any website sees). It never runs by itself.
- **New versions:** *Updates → Tell me when a new version is out* is **off** unless you switch it on; then the app asks GitHub at most once a day. *Check now* asks once when you press it. GitHub sees your internet address; nothing about you or your files is sent. *Update now* (only when you press it) downloads the new installer from this repository's releases, checks that it is exactly the published file (SHA-256), installs it and starts the app again.
- Everything you set stays on your PC in `%APPDATA%\rust-vp\settings.json` (see above).
- While a file is loaded, its **file name** is given to Windows for the media box (the one that appears with the volume or media keys, also on the lock screen). It stays on your PC.
- The "one window" feature talks only to itself on your own PC (`127.0.0.1`); nothing leaves your computer.

## 🛠️ Build it yourself

You need a recent stable [Rust](https://rustup.rs) on Windows and the libmpv library.

```bash
cargo build --release -p rust-vp      # builds target/release/rust-vp.exe
cargo test --workspace                # runs the tests
```

Put `libmpv-2.dll` (the pinned build, checked by SHA-256, is published in this repository's `libmpv-mirror-…` release) next to `rust-vp.exe`. It is loaded at run time, so a missing file shows a message instead of a crash. libmpv itself needs a `vulkan-1.dll`: most graphics drivers bring one, and the installer includes one for PCs that have none.

<details>
<summary><b>📚 For contributors</b></summary>

Read `CONTEXT.md` (what we build and the interface between the player engine and the app) and `docs/WORKFLOW.md` (who owns which files, how pull requests are reviewed and merged) first. Please keep commit messages and pull request text free of tool credits and "generated by" notes.
</details>

## ✍️ Code signing policy

**Status: the Windows builds are not code-signed yet.** That is why Windows may show "unknown publisher". The project is applying for free code signing for open-source projects. Until it is approved, nothing here is signed.

Planned once approved: free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- **Only builds made automatically from this repository** (GitHub Actions, from the public source) are signed; nothing built on anyone's own PC.
- **Team roles.** Committers and reviewers: [@frenzyali](https://github.com/frenzyali) and [@shahmeerA1](https://github.com/shahmeerA1). Changes from anyone else are reviewed by them before merging. Approvers of each signing request: [@frenzyali](https://github.com/frenzyali) and [@shahmeerA1](https://github.com/shahmeerA1). All of them use two-factor login.
- **What is signed:** `rust-vp.exe` and the installer, never a build from an unmerged pull request.
- **Privacy:** This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. See [Privacy](#-privacy) for the two optional features and what they send, and the privacy terms of the services they use: [GitHub](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) and [SubDL](https://subdl.com).

## License and credits

rust-vp is licensed under the **Apache-2.0** license (see `LICENSE`).
Video and audio decoding: [libmpv](https://mpv.io) (LGPL; license texts in `assets/licenses/`). Window and controls: [egui](https://github.com/emilk/egui). Online subtitles: [SubDL](https://subdl.com).
