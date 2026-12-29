//! The state behind the Updates page and its strip. The requests themselves are in `update.rs`.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::settings::Settings;
use crate::update;

#[derive(Default)]
pub struct Updates {
    /// The check that is running.
    rx: Option<Receiver<Option<String>>>,
    /// "Check now" was pressed: say what came of it, also when that is nothing new or a failure.
    asked: bool,
    /// What the strip says.
    message: Option<String>,
    /// The newer version the strip offers.
    newer: Option<String>,
    /// The strip answers something the user pressed, rather than the automatic check.
    wanted: bool,
    download: Download,
    /// Whether "Update now" can work for this copy; otherwise only the release page is offered.
    can_install: bool,
}

/// "Update now", step by step.
#[derive(Default)]
enum Download {
    #[default]
    None,
    Running { rx: Receiver<Result<PathBuf, String>>, progress: Arc<update::Progress> },
    /// Downloaded and checked, but the app is in use: the user says when.
    Ready(PathBuf),
}

/// What the strip above the picture shows.
pub struct Note<'a> {
    /// The news, in the heavier weight ("Version 0.3.0 is out."); empty when there is none.
    pub strong: String,
    pub text: &'a str,
    /// A newer version can be looked at.
    pub offer: bool,
    /// The words on the button that installs it, when this copy can do that.
    pub install: Option<&'static str>,
    /// It is being downloaded: closing the strip stops that.
    pub running: bool,
    /// The user asked for this, so it also shows in fullscreen.
    pub wanted: bool,
}

impl Updates {
    pub fn new() -> Self {
        // Off the window's thread: old downloads may take a moment to delete.
        std::thread::spawn(update::clean_up);
        Self { can_install: update::can_install(), ..Self::default() }
    }

    /// At start and when the setting is switched on: shows a newer version already known and, if
    /// a day has passed, looks again. Returns whether `settings` changed.
    pub fn automatic(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        if !settings.update_check {
            return false;
        }
        if update::is_newer(&settings.update_latest) && matches!(self.download, Download::None) {
            self.offer(settings.update_latest.clone());
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if !update::is_due(settings.update_checked, now) {
            return false;
        }
        // Noted before asking, so that a failure also waits until tomorrow.
        settings.update_checked = now;
        self.start(ctx);
        true
    }

    pub fn check_now(&mut self, ctx: &egui::Context) {
        if !matches!(self.download, Download::None) {
            return; // the strip already says what is going on
        }
        self.asked = true;
        self.wanted = true;
        self.newer = None;
        self.message = Some("Checking for a new version\u{2026}".to_owned());
        self.start(ctx);
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::latest());
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    fn offer(&mut self, tag: String) {
        self.message = Some(format!("You have {}.", update::CURRENT));
        self.newer = Some(tag);
    }

    /// Picks up the answer, if it has come. Returns whether `settings` changed.
    pub fn poll(&mut self, settings: &mut Settings) -> bool {
        let Some(rx) = &self.rx else { return false };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.rx = None;
        let asked = std::mem::take(&mut self.asked);
        match answer {
            Some(tag) => {
                let changed = settings.update_latest != tag;
                settings.update_latest.clone_from(&tag);
                if !matches!(self.download, Download::None) {
                    // The strip belongs to the update that is under way.
                } else if update::is_newer(&tag) {
                    self.offer(tag);
                } else if asked {
                    self.message = Some(format!("You have the newest version ({}).", update::CURRENT));
                }
                changed
            }
            None => {
                // Only the button reports a failure; the automatic check stays quiet.
                if asked {
                    self.message = Some("Could not check for a new version. Is the internet connection working?".to_owned());
                }
                false
            }
        }
    }

    pub fn open_page(&mut self) {
        if let Some(tag) = &self.newer
            && let Err(error) = update::open_release_page(tag)
        {
            self.message = Some(format!("Could not open the browser ({error})."));
        }
    }

    /// "Update now": downloads the installer on a worker thread; or, if that is done, installs it.
    pub fn update_now(&mut self, ctx: &egui::Context) {
        match std::mem::take(&mut self.download) {
            Download::None => {}
            running @ Download::Running { .. } => {
                self.download = running;
                return;
            }
            Download::Ready(installer) => return self.install(ctx, installer),
        }
        self.wanted = true;
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(update::Progress::default());
        let (worker_ctx, worker_progress) = (ctx.clone(), Arc::clone(&progress));
        std::thread::spawn(move || {
            let _ = tx.send(update::download(&worker_progress));
            worker_ctx.request_repaint();
        });
        self.download = Download::Running { rx, progress };
    }

    /// Follows the download. `in_use`: a file is open or the playlist has files, so the app is not
    /// closed without asking.
    pub fn poll_download(&mut self, ctx: &egui::Context, in_use: bool) {
        let Download::Running { rx, progress } = &self.download else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.message = Some(format!("Downloading the new version\u{2026} {} %", progress.percent()));
                return ctx.request_repaint_after(Duration::from_millis(250));
            }
            Err(TryRecvError::Disconnected) => Err("The download stopped unexpectedly.".to_owned()),
        };
        self.download = Download::None;
        match result {
            Ok(installer) if in_use => {
                self.message = Some("The new version is ready. rust-vp closes, updates and starts again.".to_owned());
                self.download = Download::Ready(installer);
            }
            Ok(installer) => self.install(ctx, installer),
            // The version stays on offer: try again, or use the release page.
            Err(error) => self.message = Some(error),
        }
    }

    /// Starts the installer and closes the app, which saves everything as on any other exit.
    fn install(&mut self, ctx: &egui::Context, installer: PathBuf) {
        match update::install(&installer) {
            Ok(()) => {
                self.message = Some("Updating\u{2026}".to_owned());
                self.newer = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                // On Windows the window looks at the command with the next picture.
                ctx.request_repaint();
            }
            Err(error) => self.message = Some(format!("The installer could not be started ({error}).")),
        }
    }

    pub fn dismiss(&mut self) {
        if let Download::Running { progress, .. } = &self.download {
            progress.cancel();
        }
        self.download = Download::None;
        self.message = None;
        self.newer = None;
        self.wanted = false;
    }

    /// What the strip above the picture says (nothing when there is nothing to say).
    pub fn note(&self) -> Option<Note<'_>> {
        let text = self.message.as_deref()?;
        let strong = self.newer.as_deref().map(|tag| format!("Version {} is out.", tag.trim_start_matches('v'))).unwrap_or_default();
        let running = matches!(self.download, Download::Running { .. });
        let offer = self.newer.is_some() && !running;
        let install = if matches!(self.download, Download::Ready(_)) { "Restart and update" } else { "Update now" };
        Some(Note { strong, text, offer, install: (offer && self.can_install).then_some(install), running, wanted: self.wanted })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_offers_what_can_be_done_at_each_step() {
        let mut updates = Updates { can_install: true, ..Updates::default() };
        assert!(updates.note().is_none(), "nothing to say");
        updates.offer("v9.9.9".to_owned());
        let note = updates.note().expect("a newer version");
        assert_eq!((note.strong.as_str(), note.install, note.offer, note.running, note.wanted), ("Version 9.9.9 is out.", Some("Update now"), true, false, false));

        let (_tx, rx) = mpsc::channel();
        updates.download = Download::Running { rx, progress: Arc::default() };
        let note = updates.note().expect("the download");
        assert_eq!((note.install, note.offer, note.running), (None, false, true), "only to be cancelled");

        updates.download = Download::Ready(PathBuf::new());
        assert_eq!(updates.note().and_then(|note| note.install), Some("Restart and update"));

        updates.can_install = false;
        updates.download = Download::None;
        let note = updates.note().expect("still newer");
        assert_eq!((note.install, note.offer), (None, true), "only the release page");
        updates.dismiss();
        assert!(updates.note().is_none());
    }
}
