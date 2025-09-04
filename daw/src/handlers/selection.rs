use crate::state::DawState;

/// Handle selection-related operations
pub struct SelectionHandler;

impl SelectionHandler {
    /// Handle clip selection
    pub fn select_clip(state: &mut DawState, clip_id: u64) {
        state.select_clip(clip_id);
    }

    /// Handle element selection
    pub fn select_element(state: &mut DawState, element_id: u64) {
        state.select_element(element_id);
    }

    /// Handle asset selection (toggle behavior)
    pub fn handle_asset_click(state: &mut DawState, asset_id: &str) {
        if state.selection.selected_asset_id.as_deref() == Some(asset_id) {
            // Deselect if clicking the same item
            state.selection.selected_asset_id = None;
        } else {
            state.select_asset(asset_id.to_string());
        }
    }

    /// Clear all selections
    pub fn clear_all(state: &mut DawState) {
        state.clear_selection();
    }
}