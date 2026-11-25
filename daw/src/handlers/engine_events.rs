use crate::{
    AudioEngineHandle,
    state::{DawState, PendingDrop, PendingDropStage},
};
use runtime::ElementType;
use runtime::engine::{EngineMessage, UIEvent};

/// Handle events from the audio engine
pub fn handle_engine_events(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
    let mut session_changed = false;
    while let Some(event) = engine_handle.receiver.pop() {
        match event {
            UIEvent::UpdatePlayhead(position) => {
                state.playhead_position = position;
            }
            UIEvent::SessionUpdated(session_info) => {
                state.update_session(session_info);
                session_changed = true;
            }
            UIEvent::OutputUnavailable(reason) => {
                state.audio_output_error = Some(reason);
            }
            UIEvent::BankLoaded(_) | UIEvent::BankUnloaded(_) => {
                // Bank info will be updated via SessionUpdated event
            }
            UIEvent::VolumeUpdate { clips, .. } => {
                state.clip_volumes = clips;
            }
        }
    }
    if session_changed {
        advance_pending_drops(state, engine_handle);
    }
    // Free anything the audio thread has finished with (e.g. a replaced session).
    engine_handle.collect_garbage();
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
                if let Err(e) = engine_handle.load_clip(
                    drop.bank_id,
                    drop.cue_id,
                    element.id,
                    &drop.asset_path,
                    0,
                ) {
                    state.status_message = Some(format!("Could not load {}: {e}", drop.asset_path));
                }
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
