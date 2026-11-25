//! Editor actions reached both from buttons and menus and from keyboard shortcuts.

use crate::{AudioEngineHandle, state::DawState};
use runtime::EngineMessage;

/// Start playback, or pause it if it is running.
pub fn toggle_play(engine: &mut AudioEngineHandle) {
    engine.send(if engine.is_playing() {
        EngineMessage::Pause
    } else {
        EngineMessage::Play
    });
}

/// Move the playhead to the start of the timeline without changing whether it plays.
pub fn return_to_start(state: &mut DawState, engine: &mut AudioEngineHandle) {
    state.playhead_position = 0;
    engine.send(EngineMessage::Seek(0));
}

/// The selected elements: the primary selection and any multi-selected with it, in ID order.
/// Empty while no element is the primary selection.
pub fn selected_elements(state: &DawState) -> Vec<u64> {
    let Some(primary) = state.selection.selected_element_id else {
        return Vec::new();
    };
    let mut ids: Vec<u64> = state
        .selection
        .selected_element_ids
        .iter()
        .copied()
        .collect();
    ids.push(primary);
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Delete the selected clip, or else the selected elements. The deletions are sent in one
/// frame, so they undo as one step.
pub fn delete_selection(state: &mut DawState, engine: &mut AudioEngineHandle) {
    if let Some(clip_id) = state.selection.selected_clip_id {
        engine.send(EngineMessage::DeleteClip(clip_id));
        state.selection.selected_clip_id = None;
        state.interaction.dragging_clip = None;
        return;
    }
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let elements = selected_elements(state);
    if elements.is_empty() {
        return;
    }
    for element_id in elements {
        engine.send(EngineMessage::DeleteElementInCue {
            bank_id,
            cue_id,
            element_id,
        });
    }
    state.selection.selected_element_id = None;
    state.selection.selected_element_ids.clear();
    state.interaction.dragging_element = None;
    state.interaction.resizing_element = None;
}

/// Copy each selected element, clips included, into its own layer (one undo step).
pub fn duplicate_selection(state: &DawState, engine: &mut AudioEngineHandle) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    for element_id in selected_elements(state) {
        engine.send(EngineMessage::DuplicateElementInCue {
            bank_id,
            cue_id,
            element_id,
        });
    }
}
