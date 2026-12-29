//! "Find subtitles online": the small window in the middle of the picture, and the search and the
//! download it starts (each on a worker thread, and only ever after the user asked).
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Ui, pos2, vec2};

use super::App;
use super::actions::Action;
use super::icons::{self, Icon};
use super::theme::{ICON, R_SEG, S1, S2, S3, S4, Text};
use super::widgets::{self, Button, Head, colors, hairline, note, one_line, put, region, text_button};
use crate::online::{self, Hit};

/// The window and what it is waiting for.
pub(super) enum Online {
    Closed,
    /// Asking for the SubDL key.
    Key,
    /// Asked once: waiting for the user to agree to send the file name to SubDL.
    Consent,
    Searching(Receiver<Result<Vec<Hit>, String>>, PathBuf),
    Results(Vec<Hit>, PathBuf),
    Downloading(Receiver<Result<PathBuf, String>>),
    /// The search or the download did not work: says why, and offers another go or another key.
    Failed(String),
}

const WIDTH: f32 = 540.0;
const HIT: f32 = 52.0;

/// A few sentences, with room around them.
fn words(ui: &mut Ui, text: &str) {
    let c = colors(ui);
    let width = ui.available_width();
    let galley = widgets::paragraph(ui, text, Text::Body, c.text_2, width - 2.0 * S3);
    let (rect, _) = ui.allocate_exact_size(vec2(width, S1 + galley.size().y + S3), Sense::hover());
    ui.painter().galley(pos2(rect.left() + S3, rect.top() + S1), galley, c.text_2);
}

/// One line with an icon: what the window is busy with.
fn busy(ui: &mut Ui, icon: Icon, text: &str) {
    let c = colors(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    icons::paint(ui.painter(), icon, pos2(rect.left() + S3 + ICON / 2.0, rect.center().y), ICON, c.text_2);
    put(ui.painter(), pos2(rect.left() + S3 + ICON + S3, rect.center().y), Align2::LEFT_CENTER, one_line(ui, text, Text::Body.regular(), c.text, rect.width()));
}

/// Buttons side by side at the left under the words; the first is the main one, and only works
/// when `ready`. Returns the number of the one pressed.
fn buttons(ui: &mut Ui, name: &str, list: &[&str], ready: bool) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0 + S2), Sense::hover());
    let mut row = region(ui, name, Rect::from_min_max(pos2(rect.left() + S3, rect.top()), pos2(rect.right() - S3, rect.bottom() - S2)), Layout::left_to_right(Align::Center));
    let mut pressed = None;
    for (index, text) in list.iter().enumerate() {
        let button = if index == 0 { Button::new(text).primary().enabled(ready) } else { Button::new(text) };
        if button.show(&mut row).clicked() {
            pressed = Some(index);
        }
        row.add_space(S2);
    }
    pressed
}

impl App {
    /// Looks for subtitles for `video` on a worker thread (only ever after the user asked).
    pub(super) fn start_online_search(&mut self, ctx: &egui::Context, video: PathBuf) {
        let key = self.settings.subdl_key.clone();
        if key.is_empty() {
            return;
        }
        let name = video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let language = self.settings.online_language.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(online::search(&key, &name, &language));
            ctx.request_repaint();
        });
        self.online = Online::Searching(rx, video);
    }

    /// Downloads result `index` and saves it next to the video (worker thread).
    pub(super) fn start_online_download(&mut self, ctx: &egui::Context, index: usize) {
        let Online::Results(hits, video) = &self.online else { return };
        let Some(hit) = hits.get(index) else { return };
        let (url, video) = (hit.url.clone(), video.clone());
        let language = self.settings.online_language.clone();
        let key = self.settings.subdl_key.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // For a series episode: the season and episode, to take the right file out of a season pack.
            let want = video.file_name().and_then(|n| online::guess_title(&n.to_string_lossy())).and_then(|g| g.episode);
            let result = online::download(&url, want, Some(&key)).and_then(|(extension, data)| {
                let path = online::output_path(&video, &language, &extension);
                std::fs::write(&path, data)
                    .map(|()| path)
                    .map_err(|_| "Could not save the subtitle next to the video (is the folder read-only?).".to_owned())
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.online = Online::Downloading(rx);
    }

    /// Picks up the answer of the online search or download, if it has come.
    pub(super) fn poll_online(&mut self) -> Option<Action> {
        match &self.online {
            Online::Searching(rx, video) => match rx.try_recv() {
                Ok(Ok(hits)) => {
                    let video = video.clone();
                    self.online = Online::Results(hits, video);
                }
                Ok(Err(text)) => self.online = Online::Failed(text),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.online = Online::Closed,
            },
            Online::Downloading(rx) => match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.online = Online::Closed;
                    return Some(Action::LoadSubtitle(path));
                }
                Ok(Err(text)) => self.online = Online::Failed(text),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.online = Online::Closed,
            },
            _ => {}
        }
        None
    }

    /// The window. Returns what the user asked for.
    pub(super) fn online_window(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        if matches!(self.online, Online::Closed) {
            return actions;
        }
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 2.0 * S4);
        // Esc closes it, also while the key box has the keyboard.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            actions.push(Action::OnlineClose);
        }
        widgets::floating(ctx, Id::unique("online_window"), Align2::CENTER_CENTER, screen.center(), width, 16, |ui| {
            let c = colors(ui);
            if Head::new("Find subtitles online").close().show(ui).close {
                actions.push(Action::OnlineClose);
            }
            match &self.online {
                Online::Closed => {}
                Online::Key => {
                    words(ui, "Online subtitle search needs a free SubDL key. Make one in your account on subdl.com, then paste it here. It is kept in your settings file on this PC.");
                    let field = Rect::from_min_size(pos2(ui.cursor().left() + S3, ui.cursor().top()), vec2(ui.available_width() - 2.0 * S3, 36.0));
                    let edit = egui::TextEdit::singleline(&mut self.key_input)
                        .password(true)
                        .hint_text("SubDL key")
                        .font(Text::Body.regular())
                        .margin(egui::Margin::symmetric(S3 as i8, S2 as i8))
                        .desired_width(field.width() - 2.0 * S3);
                    let edited = ui.put(field, edit);
                    ui.add_space(S3);
                    // Ready for typing or pasting as soon as the window is there.
                    if !self.key_asked {
                        self.key_asked = true;
                        edited.request_focus();
                    }
                    // A key is one word. Said at once, so that "Save" never does nothing without a reason.
                    let typed = !self.key_input.trim().is_empty();
                    let usable = online::clean_key(&self.key_input).is_some();
                    if typed && !usable {
                        let words = one_line(ui, "That cannot be a key: a key is one word, without spaces.", Text::Caption.regular(), c.danger, field.width());
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), words.size().y + S2), Sense::hover());
                        put(ui.painter(), pos2(rect.left() + S3, rect.top()), Align2::LEFT_TOP, words);
                    }
                    let entered = usable && edited.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    match buttons(ui, "online_key", &["Save", "Cancel"], usable) {
                        Some(0) => actions.push(Action::OnlineKeySave),
                        Some(_) => actions.push(Action::OnlineClose),
                        None if entered => actions.push(Action::OnlineKeySave),
                        None => {}
                    }
                }
                Online::Consent => {
                    words(
                        ui,
                        "To find subtitles, rust-vp sends the name of the video file (not the video) and the language you pick to SubDL (subdl.com), which also sees your internet address. Nothing is sent unless you ask for it here. Subtitles are saved next to the video.",
                    );
                    match buttons(ui, "online_consent", &["OK, go ahead", "Cancel"], true) {
                        Some(0) => actions.push(Action::OnlineAgree),
                        Some(_) => actions.push(Action::OnlineClose),
                        None => {}
                    }
                }
                // No turning wheel: nothing in this interface moves by itself.
                Online::Searching(..) => busy(ui, Icon::Search, "Searching\u{2026}"),
                Online::Downloading(_) => busy(ui, Icon::Update, "Downloading\u{2026}"),
                Online::Failed(why) => {
                    words(ui, why);
                    match buttons(ui, "online_failed", &["Try again", "Change key", "Close"], true) {
                        Some(0) => actions.push(Action::OnlineFind),
                        Some(1) => actions.push(Action::OnlineKey),
                        Some(_) => actions.push(Action::OnlineClose),
                        None => {}
                    }
                }
                Online::Results(hits, video) => {
                    let current = self.settings.online_language.as_str();
                    let language = online::LANGUAGES.iter().find(|(code, _)| *code == current).map_or(current, |(_, name)| *name);
                    // The language, and the file the search was for.
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0 + 10.0), Sense::hover());
                    let mut query = region(ui, "online_query", Rect::from_min_max(pos2(rect.left() + S3, rect.top()), pos2(rect.right() - S3, rect.top() + 36.0)), Layout::left_to_right(Align::Center));
                    egui::ComboBox::from_id_salt("online_language").selected_text(egui::RichText::new(language).font(Text::Body.strong())).height(280.0).show_ui(&mut query, |ui| {
                        for (code, name) in online::LANGUAGES {
                            if ui.selectable_label(*code == current, *name).clicked() && *code != current {
                                actions.push(Action::OnlineLanguage((*code).to_owned()));
                            }
                        }
                    });
                    query.add_space(S2);
                    let stem = video.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
                    widgets::label(&mut query, &format!("for \u{201c}{stem}\u{201d}"), Text::Body.regular(), c.text_2).on_hover_text(video.to_string_lossy());

                    if hits.is_empty() {
                        words(ui, "No subtitles found for this file name in that language.");
                    }
                    egui::ScrollArea::vertical().max_height((screen.height() - 260.0).clamp(HIT, 5.0 * HIT)).auto_shrink([false, true]).show(ui, |ui| {
                        for (index, hit) in hits.iter().enumerate() {
                            let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), HIT), Sense::hover());
                            if row.contains_pointer() {
                                ui.painter().rect_filled(rect, CornerRadius::same(R_SEG), c.surface_3);
                            }
                            let add = Rect::from_min_size(pos2(rect.right() - S2 - 52.0, rect.center().y - 14.0), vec2(52.0, 28.0));
                            let button = if index == 0 { Button::new("Add").small().primary() } else { Button::new("Add").small() };
                            if button.put(ui, add, row.id.with("add")).clicked() {
                                actions.push(Action::OnlineUse(index));
                            }
                            let room = add.left() - S3 - (rect.left() + S3);
                            let mut detail = format!("{language} \u{b7} {:.0}% match", hit.score * 100.0);
                            if hit.hearing_impaired {
                                detail.push_str(" \u{b7} for the hard of hearing");
                            }
                            put(ui.painter(), pos2(rect.left() + S3, rect.top() + 9.0), Align2::LEFT_TOP, one_line(ui, &hit.release, Text::Body.strong(), c.text, room));
                            put(ui.painter(), pos2(rect.left() + S3, rect.bottom() - 9.0), Align2::LEFT_BOTTOM, one_line(ui, &detail, Text::Caption.regular(), c.text_3, room));
                        }
                    });
                    hairline(ui);
                    let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                    let mut right = region(ui, "online_foot", Rect::from_min_max(foot.min, pos2(foot.right() - S1, foot.bottom())), Layout::right_to_left(Align::Center));
                    if text_button(&mut right, "Change key", None, None).clicked() {
                        actions.push(Action::OnlineKey);
                    }
                    let sent = one_line(ui, "SubDL gets the file name, language, your key and internet address.", Text::Caption.regular(), c.text_3, right.available_width() - S3);
                    put(ui.painter(), pos2(foot.left() + S3, foot.center().y), Align2::LEFT_CENTER, sent);
                }
            }
            if matches!(self.online, Online::Searching(..) | Online::Downloading(_)) {
                note(ui, "This can take a few seconds.");
            }
        });
        actions
    }
}
