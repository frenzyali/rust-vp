//! The state behind the "Updates" menu and its bar. The requests themselves are in `update.rs`.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::actions::Action;
use crate::settings::Settings;
use crate::update;

#[derive(Default)]
pub struct Updates {
    /// The check that is running.
    rx: Option<Receiver<Option<String>>>,
    /// "Check now" was pressed: say what came of it, also when that is nothing new or a failure.
    asked: bool,
    /// What the bar says.
    message: Option<String>,
    /// The newer version the bar offers.
    newer: Option<String>,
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
            return; // the bar already says what is going on
        }
        self.asked = true;
        self.newer = None;
        self.message = Some("Checking for a new version...".to_owned());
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
        self.message = Some(format!("Version {} is out.", tag.trim_start_matches('v')));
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
                    // The bar belongs to the update that is under way.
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
                self.message = Some(format!("Downloading the new version... {} %", progress.percent()));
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
                self.message = Some("Updating...".to_owned());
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
    }

    /// The bar above the picture (nothing when there is nothing to say).
    pub fn bar(&self, ui: &mut egui::Ui) -> Option<Action> {
        self.message.as_ref()?;
        egui::Panel::top("update").show(ui, |ui| self.row(ui)).inner
    }

    /// What the bar says, with its buttons. Fullscreen shows it above the floating controls.
    pub fn row(&self, ui: &mut egui::Ui) -> Option<Action> {
        let message = self.message.as_deref()?;
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(message);
            let running = matches!(self.download, Download::Running { .. });
            if self.newer.is_some() && !running {
                if self.can_install {
                    let label = if matches!(self.download, Download::Ready(_)) { "Restart and update" } else { "Update now" };
                    if ui.button(label).clicked() {
                        action = Some(Action::UpdateNow);
                    }
                }
                if ui.button("Open release page").clicked() {
                    action = Some(Action::OpenReleasePage);
                }
            }
            if ui.small_button(if running { "Cancel" } else { "Dismiss" }).clicked() {
                action = Some(Action::DismissUpdate);
            }
        });
        action
    }
}
