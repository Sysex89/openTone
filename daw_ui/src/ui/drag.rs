//! Whether a drag on a field is under way, for the edits it makes to undo as one step.

use eframe::egui;

/// Whether a widget (a number field, a slider) has been dragged since an earlier frame and
/// still is. An edit a field makes now carries on that drag: it continues the undo step the
/// drag began, however long the pointer pauses (the engine joins edits of one thing only a
/// second apart). One pointer drags one thing, so the edit comes from the field dragged.
pub fn drag_under_way(ui: &egui::Ui) -> bool {
    let ctx = ui.ctx();
    ctx.dragged_id().is_some() && ctx.drag_started_id().is_none()
}
