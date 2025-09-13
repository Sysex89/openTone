use runtime::engine::UIEvent;
use crate::{AudioEngineHandle, state::DawState};

/// Handle events from the audio engine
pub fn handle_engine_events(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
    while let Some(event) = engine_handle.receiver.pop() {
        match event {
            UIEvent::UpdatePlayhead(position) => {
                state.playhead_position = position;
            }
            UIEvent::SessionUpdated(session_info) => {
                state.update_session(session_info);
            }
            UIEvent::CueUpdated(_) => {
                // CueUpdated events are no longer needed since we use SessionUpdated
            }
            UIEvent::BankLoaded(bank_id) => {
                println!("Bank {} loaded", bank_id);
                // Bank info will be updated via SessionUpdated event
            }
            UIEvent::BankUnloaded(bank_id) => {
                println!("Bank {} unloaded", bank_id);
                // Bank info will be updated via SessionUpdated event
            }
            UIEvent::VolumeUpdate { clips, .. } => {
                state.clip_volumes = clips;
            }
        }
    }
}