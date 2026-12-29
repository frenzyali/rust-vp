<div align="center">

<img src="assets/icon/rust-vp.png" alt="rust-vp icon" width="112">

# rust-vp

**A clean, VLC-style video player for Windows, written in Rust.**
Plays nearly everything, remembers where you stopped, and keeps out of your way.

[![Build](https://github.com/frenzyali/rust-vp/actions/workflows/ci.yml/badge.svg)](https://github.com/frenzyali/rust-vp/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-0078D4.svg)

[Install](#-install) · [Use it](#-use-it) · [Subtitles](#-subtitles) · [Themes](#-themes) · [Privacy](#-privacy) · [Build it](#-build-it-yourself) · [Code signing](#-code-signing-policy)

</div>

---

<div align="center">

<img src="assets/screenshots/tour.gif" alt="Animated tour of rust-vp: the player, the controls, playback speed, subtitles and the playlist" width="860">

</div>

**Click to look closer:**

<details>
<summary><b>▶️ The player</b></summary>
<br>

![rust-vp playing a video with the playlist open](assets/screenshots/player.png)
</details>

<details>
<summary><b>🎛️ Controls</b></summary>
<br>

![The Controls popover: speed, audio, picture, sleep timer, chapters and more](assets/screenshots/controls.png)
</details>

<details>
<summary><b>💬 Subtitles</b></summary>
<br>

![The Subtitles popover with the subtitle tracks of the video](assets/screenshots/subtitles.png)
</details>

<details>
<summary><b>⏩ Playback speed</b></summary>
<br>

![The Speed page, from 0.25x to 4x](assets/screenshots/speed.png)
</details>

<details>
<summary><b>📃 Playlist</b></summary>
<br>

![Six files in the playlist, with the buttons to move or remove one](assets/screenshots/playlist.png)
</details>

<details>
<summary><b>🌙 Just the video</b></summary>
<br>

![The player with the playlist hidden](assets/screenshots/clean-view.png)
</details>

<details>
<summary><b>👋 Start screen</b></summary>
<br>

![The start screen, with the files to carry on watching](assets/screenshots/start.png)
</details>

<details>
<summary><b>🎨 Themes</b></summary>
<br>

![The Theme page in the four themes that come with rust-vp: Midnight, Forest, Ember and Paper. Plum, last in the list, is a theme file of your own.](assets/screenshots/themes.png)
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

**Portable (no install):** download `rust-vp-portable.zip` from the same release page, unpack it and run `rust-vp.exe`. Settings and your own themes stay in the `data` folder beside it (wherever this page says `%APPDATA%\rust-vp`, a portable copy uses that folder). To update, unpack the new zip over the old folder. It does not appear in *Open with* by itself. (Available from the release after 0.2.0.)

> **Windows may say "unknown publisher"** the first time, because the program is not code-signed yet. See the [code signing policy](#-code-signing-policy).

## ▶️ Use it

Open files with the **folder button** on the bar (or `Ctrl+O`), **drag them onto the window** (a whole folder works too), or give them on the command line, which is also what Windows "Open with" does. Several files make a playlist. A single episode is followed by the next one in its folder when their names match up to the first number (the switch for it is at the bottom of the playlist). Starting rust-vp again, for example by opening another video from Explorer, uses the window that is already open.

The bar under the picture has only what is needed all the time: play, sound, and at the right open, subtitles, playlist, **Controls** (the sliders), mini player and fullscreen. Everything else is under **Controls**: speed, audio, picture, a sleep timer (15 to 90 minutes, or the end of the file), chapters, repeating a section, the theme and updates. Whatever is not at its normal setting shows as a small label on the bar. Point at a button to see its name and its key.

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
| `A`, `Z` | step through picture shapes (fill the window, 16:9, 4:3, 2.35:1) for this file, zoom |
| `C` | save the current picture as a file in `Pictures\rust-vp` |
| `B` | repeat a section: press at its start, at its end, and once more to stop |
| `L` | show / hide the playlist |
| `S`, `R` | shuffle, cycle repeat (off / all / one) |
| `Ctrl+O`, `Ctrl+A` | open files, add files to the playlist |

Point at the seek bar to see a small picture of that moment.
</details>

<details>
<summary><b>🔍 RTX upscaling (NVIDIA RTX cards)</b></summary>

*Controls → Picture → RTX upscaling* lets the graphics card sharpen videos that are shown larger than they are (NVIDIA RTX Video Super Resolution). It is **off** until you switch it on, because the card then uses more power. It also has to be on in the NVIDIA app: *System → Video → Super Resolution*. The Picture page says whether it is really working, and if not, why. Videos that are already as large as the window, and HDR videos, play as usual.
</details>

<details>
<summary><b>💾 What it remembers, and where</b></summary>

Volume, mute, playback speed, subtitle size, clear voices, fill the window (when chosen on the Picture page), RTX upscaling, shuffle, repeat, the theme, window size and place, the last 10 files you opened, and where you stopped in each file (together with its subtitle and sound timing, if you shifted them) are stored in `%APPDATA%\rust-vp\settings.json`. **That file contains the full paths of those files.** *Clear history* (on the start screen, and under *Recent* in the playlist) forgets the recent files and the positions. If the settings file is damaged it is kept as `settings.json.bad` and the app starts with defaults; it is never overwritten.
</details>

## 💬 Subtitles

- The **Subtitles** button on the bar switches subtitle tracks; *Controls → Audio* switches the sound.
- A subtitle file with the same name as the video (`movie.srt`) is loaded automatically, also for the videos of a dropped folder. You can also drop a subtitle file on the window.
- Subtitles too early or too late? *Subtitles → Size and timing* moves them by a tenth of a second (hold `Shift` for a whole second) and has a slider for the text size; `G` / `H` do the same from the keyboard.
- **Find subtitles online…** (under the Subtitles button) searches [SubDL](https://subdl.com), saves the one you choose next to the video (for example `movie.EN.srt`) and loads it. An existing file is never overwritten. It needs your own SubDL key (from your account on subdl.com), which you paste in once; it is kept in your settings file. The search is **off until you agree** to a short note the first time.

## 🎨 Themes

*Controls → Theme* changes the colours: **Midnight** (the one it starts with), **Forest**, **Ember** and the light **Paper**.

You can add your own. *Open the themes folder…* on that page opens `%APPDATA%\rust-vp\themes`; every `.json` file in it is a theme: 15 colours, each written as `#rrggbb`. The folder starts with an example to copy (`plum.json`) and a short note that says what each colour is for. A theme changes colours only. A file that is not complete, or whose text would be hard to read on its background, is not offered, and the Theme page says what is wrong with it.

## 🔒 Privacy

- **No telemetry, no accounts, no ads.** The program does not "phone home".
- Only two things ever use the internet, and only if you ask: *Find subtitles online…* and new versions (the check and *Update now*). *Find subtitles online…* sends the **file name** of the video (not the video), the language you picked, and your internet address (as any website sees). It never runs by itself.
- **New versions:** *Controls → Updates → Tell me when a new version is out* is **off** unless you switch it on; then the app asks GitHub at most once a day. *Check now* asks once when you press it. GitHub sees your internet address; nothing about you or your files is sent. *Update now* (only when you press it) downloads the new installer from this repository's releases, checks that it is exactly the published file (SHA-256), installs it and starts the app again.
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
Video and audio decoding: [libmpv](https://mpv.io) (LGPL; license texts in `assets/licenses/`). Window and controls: [egui](https://github.com/emilk/egui). Typeface: [Inter](https://rsms.me/inter/) (SIL Open Font License; `assets/licenses/Inter-OFL.txt`). Online subtitles: [SubDL](https://subdl.com).
