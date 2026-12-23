//! The state behind the "Updates" menu and its bar. The request itself is in `update.rs`.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;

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
}

impl Updates {
    /// At start and when the setting is switched on: shows a newer version already known and, if
    /// a day has passed, looks again. Returns whether `settings` changed.
    pub fn automatic(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        if !settings.update_check {
            return false;
        }
        if update::is_newer(&settings.update_latest) {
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
                if update::is_newer(&tag) {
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

    pub fn dismiss(&mut self) {
        self.message = None;
        self.newer = None;
    }

    /// The bar above the picture (nothing when there is nothing to say).
    pub fn bar(&self, ui: &mut egui::Ui) -> Option<Action> {
        let message = self.message.as_deref()?;
        let mut action = None;
        egui::Panel::top("update").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(message);
                if self.newer.is_some() && ui.button("Open release page").clicked() {
                    action = Some(Action::OpenReleasePage);
                }
                if ui.small_button("Dismiss").clicked() {
                    action = Some(Action::DismissUpdate);
                }
            });
        });
        action
    }
}
