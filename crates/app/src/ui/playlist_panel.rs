//! The playlist side panel: the list, with click to play, move, remove, add and clear.

use super::actions::Action;
use crate::playlist::Playlist;

fn display_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

pub fn show(ui: &mut egui::Ui, playlist: &Playlist) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.horizontal(|ui| {
        ui.strong(format!("Playlist ({})", playlist.items().len()));
        if ui.button("Add").clicked() {
            actions.push(Action::AddDialog);
        }
        if ui.add_enabled(!playlist.is_empty(), egui::Button::new("Clear")).clicked() {
            actions.push(Action::ClearPlaylist);
        }
    });
    ui.separator();
    if playlist.is_empty() {
        ui.label("Empty. Use Open, or drop files on the window.");
        return actions;
    }
    let last = playlist.items().len() - 1;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (i, path) in playlist.items().iter().enumerate() {
            // Buttons first (right to left), so the name gets whatever space is left and is cut off
            // with "..." instead of pushing the buttons out of the panel.
            let row_size = egui::vec2(ui.available_width(), 24.0);
            ui.allocate_ui_with_layout(row_size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("X").clicked() {
                    actions.push(Action::RemoveAt { index: i, path: path.clone() });
                }
                if ui.add_enabled(i < last, egui::Button::new("Dn").small()).clicked() {
                    actions.push(Action::MoveItem { from: i, to: i + 1, path: path.clone() });
                }
                if ui.add_enabled(i > 0, egui::Button::new("Up").small()).clicked() {
                    actions.push(Action::MoveItem { from: i, to: i - 1, path: path.clone() });
                }
                let current = playlist.current_index() == Some(i);
                let label = format!("{}. {}", i + 1, display_name(path));
                let row = ui.add(egui::Button::selectable(current, label).truncate());
                if row.on_hover_text(path.to_string_lossy()).clicked() {
                    actions.push(Action::PlayIndex { index: i, path: path.clone() });
                }
            });
        }
    });
    actions
}
