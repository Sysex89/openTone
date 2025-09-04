use runtime::engine::UIEvent;
use crate::{AudioEngineHandle, state::DawState};

/// Handle events from the audio engine
pub fn handle_engine_events(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
    while let Some(event) = engine_handle.receiver.pop() {
        match event {
            UIEvent::UpdatePlayhead(position) => {
                state.playhead_position = position;
            }
            UIEvent::CueUpdated(tracks) => {
                state.tracks = tracks;
            }
            UIEvent::VolumeUpdate { clips, .. } => {
                state.clip_volumes = clips;
            }
        }
    }
}