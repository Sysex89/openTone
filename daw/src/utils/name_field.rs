//! A one-line text field for renaming something the engine owns.

use eframe::egui;

/// Show a text field holding `current` and return the new name once an edit is finished:
/// Enter, or focus moving elsewhere (a click outside counts, in the frame of the press).
/// Escape abandons the edit, and an empty or unchanged name is ignored.
///
/// While the field has focus it edits a draft kept in egui's memory, so the engine sees one
/// rename (one undo step) per edit rather than one per keystroke. `id` must be unique to
/// what is being renamed.
pub fn name_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &str,
    width: f32,
) -> (egui::Response, Option<String>) {
    let draft_id = id.with("draft");
    let mut text = ui
        .data(|d| d.get_temp::<String>(draft_id))
        .unwrap_or_else(|| current.to_owned());
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(width),
    );
    let mut finished = None;
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(draft_id, text));
    } else {
        if response.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            let name = text.trim();
            if !name.is_empty() && name != current {
                finished = Some(name.to_owned());
            }
        }
        // Unfocused, the field shows the engine's name (it may change through undo).
        ui.data_mut(|d| d.remove::<String>(draft_id));
    }
    (response, finished)
}
