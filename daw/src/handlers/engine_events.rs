use crate::handlers::mark_drag::MarkKind;
use crate::handlers::project::finish_project_load;
use crate::{
    AudioEngineHandle,
    state::{DawState, PendingDrop, PendingDropStage},
};
use runtime::{ElementType, EngineMessage, UIEvent};

/// Handle events from the audio engine
pub fn handle_engine_events(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
    let mut session_changed = false;
    let events: Vec<UIEvent> = engine_handle.poll_events().collect();
    for event in events {
        match event {
            UIEvent::UpdatePlayhead(position) => {
                state.playhead_position = position;
            }
            UIEvent::SessionUpdated(session_info) => {
                let shown = (state.current_bank_id, state.current_cue_id);
                let engine_has_cue = session_info.active_cue.is_some();
                state.update_session(session_info);
                if !engine_has_cue {
                    stay_in_bank(state, engine_handle, shown);
                }
                session_changed = true;
                select_new_mark(state);
            }
            UIEvent::OutputUnavailable(reason) => {
                state.audio_output_error = Some(reason);
            }
            UIEvent::BankLoaded(_) | UIEvent::BankUnloaded(_) => {
                // The bank list itself arrives with SessionUpdated.
            }
            UIEvent::ClipLoadFailed { path, error } => {
                state.status_message = Some(format!("Could not load {path}: {error}"));
            }
            UIEvent::CueChanged {
                voice: runtime::MAIN_VOICE,
                bank_id,
                cue_id,
                position,
            } => {
                // A change of cue happened: show the cue now playing.
                state.current_bank_id = Some(bank_id);
                state.current_cue_id = Some(cue_id);
                state.clear_selection();
                state.cancel_interactions();
                state.sync_loop_from_current_cue();
                state.playhead_position = position;
            }
            UIEvent::CueChanged { .. }
            | UIEvent::StateChanged { .. }
            | UIEvent::VoiceStarted { .. }
            | UIEvent::VoiceEnded { .. }
            | UIEvent::MarkerReached { .. }
            | UIEvent::Looped { .. }
            | UIEvent::Jumped { .. }
            | UIEvent::Beat { .. }
            | UIEvent::CueEnded { .. } => {}
        }
    }
    if session_changed {
        advance_pending_drops(state, engine_handle);
    }
    finish_project_load(state, engine_handle);
}

/// Move queued asset drops forward now that the engine may have created their layer/element.
fn advance_pending_drops(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
    let pending = std::mem::take(&mut state.pending_drops);
    for mut drop in pending {
        let Some(cue) = state
            .banks
            .iter()
            .find(|b| b.id == drop.bank_id)
            .and_then(|b| b.cue_infos.iter().find(|c| c.id == drop.cue_id))
        else {
            continue; // cue vanished: abandon the drop
        };
        match &drop.stage {
            PendingDropStage::AwaitLayer { known_layers } => {
                let Some(layer) = cue.layers.iter().find(|l| !known_layers.contains(&l.id)) else {
                    state.pending_drops.push(drop);
                    continue;
                };
                let layer_id = layer.id;
                let known_elements = layer.elements.iter().map(|e| e.id).collect();
                // Layer, element and clip of one drop undo together.
                engine_handle.continue_undo_step();
                send_add_element(engine_handle, &drop, layer_id);
                drop.stage = PendingDropStage::AwaitElement {
                    layer_id,
                    known_elements,
                };
                state.pending_drops.push(drop);
            }
            PendingDropStage::AwaitElement {
                layer_id,
                known_elements,
            } => {
                let new_element = cue
                    .layers
                    .iter()
                    .find(|l| l.id == *layer_id)
                    .and_then(|l| l.elements.iter().find(|e| !known_elements.contains(&e.id)));
                let Some(element) = new_element else {
                    state.pending_drops.push(drop);
                    continue;
                };
                engine_handle.continue_undo_step();
                engine_handle.load_clip(drop.bank_id, drop.cue_id, element.id, &drop.asset_path, 0);
            }
        }
    }
}

/// Ask the engine for a new element sized for the dropped asset.
pub fn send_add_element(engine_handle: &mut AudioEngineHandle, drop: &PendingDrop, layer_id: u64) {
    engine_handle.send(EngineMessage::AddElementToCue {
        bank_id: drop.bank_id,
        cue_id: drop.cue_id,
        layer_id,
        element_type: ElementType::Sequential,
        name: drop.element_name.clone(),
        start_time_samples: drop.start_samples,
        duration_samples: drop.duration_samples,
    });
}

/// Select the marker or jump region just added: the newest (IDs only grow).
fn select_new_mark(state: &mut DawState) {
    let Some(kind) = state.selection.select_new_mark.take() else {
        return;
    };
    let newest = state.current_cue().and_then(|cue| match kind {
        MarkKind::Marker => cue.markers.iter().map(|m| m.id).max(),
        MarkKind::Jump => cue.jumps.iter().map(|j| j.id).max(),
        MarkKind::Tempo => cue.tempo.iter().map(|t| t.id).max(),
    });
    match (kind, newest) {
        (MarkKind::Marker, Some(id)) => state.select_marker(id),
        (MarkKind::Jump, Some(id)) => state.select_jump(id),
        (MarkKind::Tempo, Some(id)) => state.select_tempo(id),
        _ => {}
    }
}

/// After the cue on show (`shown`, as bank and cue) is deleted and the engine has no cue
/// to follow: stay in its bank, on the first cue left in it (none, if it is empty now),
/// and have the engine play and edit that cue.
fn stay_in_bank(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    shown: (Option<runtime::BankId>, Option<runtime::CueId>),
) {
    let (Some(bank_id), Some(cue_id)) = shown else {
        return;
    };
    let Some(bank) = state.banks.iter().find(|b| b.id == bank_id) else {
        return; // the bank went too
    };
    if bank.cue_infos.iter().any(|c| c.id == cue_id) {
        return; // the cue is still there
    }
    let first = bank.cue_infos.first().map(|c| c.id);
    crate::handlers::banks::show_cue(state, engine, bank_id, first);
}
