//! Edits to settings of the whole session: its fades, master volume, ducking and state
//! groups.

use runtime::{AudioEngineHandle, Ducking, EngineMessage, NamedState, StateGroup};

use crate::handlers::banks::free_name;

/// How long playback fades out on stopping or changing cue, and in on resuming. With
/// `continues` (here and below), as part of a drag's undo step.
pub fn set_fade_time(engine: &mut AudioEngineHandle, ms: u32, continues: bool) {
    send(engine, EngineMessage::SetFadeTime { ms }, continues);
}

pub fn set_master_volume(engine: &mut AudioEngineHandle, volume: f32, continues: bool) {
    send(engine, EngineMessage::SetMasterVolume { volume }, continues);
}

/// How far, and how fast, the music and beds dip while a game ducks them.
pub fn set_ducking(engine: &mut AudioEngineHandle, duck: Ducking, continues: bool) {
    send(engine, EngineMessage::SetDucking { duck }, continues);
}

fn send(engine: &mut AudioEngineHandle, message: EngineMessage, continues: bool) {
    if continues {
        engine.continue_undo_step();
    }
    engine.send(message);
}

/// Replace the state group at `index`.
pub fn set_state_group(engine: &mut AudioEngineHandle, index: usize, group: StateGroup) {
    engine.send(EngineMessage::SetStateGroup { index, group });
}

pub fn delete_state_group(engine: &mut AudioEngineHandle, index: usize) {
    engine.send(EngineMessage::DeleteStateGroup { index });
}

/// Add a state group named "Group n" (see [`free_name`]): a game sets states by the
/// group's name.
pub fn add_state_group(engine: &mut AudioEngineHandle, groups: &[StateGroup]) {
    let name = free_name("Group", groups.iter().map(|g| g.name.as_str()));
    engine.send(EngineMessage::AddStateGroup { name });
}

/// A state for `group`, named "State n" (see [`free_name`]) and playing nothing.
pub fn new_state(group: &StateGroup) -> NamedState {
    NamedState {
        name: free_name("State", group.states.iter().map(|s| s.name.as_str())),
        cue: None,
    }
}
