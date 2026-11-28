use crate::state::DawState;

/// Handle selection-related operations
pub struct SelectionHandler;

impl SelectionHandler {
    /// Handle clip selection
    pub fn select_clip(state: &mut DawState, clip_id: u64) {
        state.select_clip(clip_id);
    }

    /// Handle element selection with multi-select support
    pub fn select_element_with_modifiers(state: &mut DawState, element_id: u64, ctrl_held: bool) {
        if ctrl_held {
            // Multi-select: add/remove from selection. A selected clip or asset is let go.
            // The primary element is one of the selection, however it was chosen.
            if let Some(primary) = state.selection.selected_element_id {
                state.selection.selected_element_ids.insert(primary);
            }
            state.selection.selected_clip_id = None;
            state.selection.selected_asset_id = None;
            state.selection.selected_layer_id = None;
            state.selection.selected_marker_id = None;
            state.selection.selected_jump_id = None;
            state.selection.selected_tempo_id = None;
            if state.selection.selected_element_ids.contains(&element_id) {
                state.selection.selected_element_ids.remove(&element_id);
                // If removing the primary selection, clear it
                if state.selection.selected_element_id == Some(element_id) {
                    state.selection.selected_element_id =
                        state.selection.selected_element_ids.iter().next().copied();
                }
            } else {
                state.selection.selected_element_ids.insert(element_id);
                state.selection.selected_element_id = Some(element_id); // Make it the primary
            }
        } else {
            // Single select: clear multi-selection and select this one
            state.selection.selected_element_ids.clear();
            state.selection.selected_element_ids.insert(element_id);
            state.select_element(element_id);
        }
    }

    /// Selection for a right-click on an element: inside the current selection it is kept
    /// (the menu acts on all of it) with this element made the primary one; anywhere else
    /// this element alone is selected.
    pub fn select_element_for_menu(state: &mut DawState, element_id: u64) {
        let in_selection = state.selection.selected_element_id == Some(element_id)
            || state.selection.selected_element_ids.contains(&element_id);
        if in_selection {
            state.selection.selected_element_ids.insert(element_id);
            state.select_element(element_id);
        } else {
            Self::select_element_with_modifiers(state, element_id, false);
        }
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
