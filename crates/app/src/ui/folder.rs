//! "Next in folder": a file opened on its own is followed by the next episode beside it.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;

use super::App;
use crate::media;

/// The answer of the worker thread, and the file that ended.
pub type Lookup = (Receiver<Option<PathBuf>>, PathBuf);

impl App {
    /// Called when a file ended with nothing after it. The folder is read on a worker thread (it
    /// may be a slow network drive).
    pub(super) fn find_next_episode(&mut self, ctx: &egui::Context) {
        if !self.one_file_opened || !self.settings.next_in_folder {
            return;
        }
        let Some(ended) = self.playlist.current().map(Path::to_path_buf) else { return };
        let (tx, rx) = mpsc::channel();
        let (ctx, video) = (ctx.clone(), ended.clone());
        std::thread::spawn(move || {
            let _ = tx.send(media::next_in_folder(&video));
            ctx.request_repaint();
        });
        self.next_episode = Some((rx, ended));
    }

    /// Plays what the lookup found, unless the user has done something else in the meantime.
    pub(super) fn poll_next_episode(&mut self) {
        let Some((rx, ended)) = &self.next_episode else { return };
        let found = match rx.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let still_wanted = self.finished
            && self.one_file_opened
            && self.settings.next_in_folder
            && self.playlist.current() == Some(ended.as_path());
        self.next_episode = None;
        if let (true, Some(next)) = (still_wanted, found)
            && let Some(index) = self.playlist.add([next])
            && let Some(path) = self.playlist.select(index)
        {
            self.play(&path, false);
        }
    }
}
