//! Edits to settings of the whole session: its fades, master volume, ducking and state
//! groups.

use opentone_runtime::{
    AudioEngineHandle, Bus, BusId, Ducking, EngineMessage, NamedState, StateGroup,
};

use crate::handlers::banks::free_name;

/// How long playback fades out on stopping or changing cue, and in on resuming. With
/// `continues` (here and below), as part of a drag's undo step.
pub fn set_fade_time(engine: &mut AudioEngineHandle, ms: u32, continues: bool) {
    send(engine, EngineMessage::SetFadeTime { ms }, continues);
}

pub fn set_master_volume(engine: &mut AudioEngineHandle, volume: f32, continues: bool) {
    send(engine, EngineMessage::SetMasterVolume { volume }, continues);
}

/// How far, and how fast, ducked buses dip while a game ducks them.
pub fn set_ducking(engine: &mut AudioEngineHandle, duck: Ducking, continues: bool) {
    send(engine, EngineMessage::SetDucking { duck }, continues);
}

/// Add a mixer bus named `"Bus n"` (see [`free_name`]).
pub fn add_bus(engine: &mut AudioEngineHandle, buses: &[Bus]) {
    let name = free_name("Bus", buses.iter().map(|b| b.name.as_str()));
    engine.send(EngineMessage::AddBus { name });
}

/// Delete mixer bus `bus_id` (the engine keeps at least one bus).
pub fn delete_bus(engine: &mut AudioEngineHandle, bus_id: BusId) {
    engine.send(EngineMessage::DeleteBus { bus_id });
}

/// Rename mixer bus `bus_id` (also updates cues routed to it).
pub fn rename_bus(engine: &mut AudioEngineHandle, bus_id: BusId, name: String) {
    engine.send(EngineMessage::RenameBus { bus_id, name });
}

/// Set mixer bus `bus_id`'s authoring volume (linear gain `>= 0.0`).
pub fn set_bus_volume(engine: &mut AudioEngineHandle, bus_id: BusId, volume: f32, continues: bool) {
    send(
        engine,
        EngineMessage::SetBusVolume { bus_id, volume },
        continues,
    );
}

/// Mute or unmute mixer bus `bus_id`.
pub fn set_bus_mute(engine: &mut AudioEngineHandle, bus_id: BusId, mute: bool) {
    engine.send(EngineMessage::SetBusMute { bus_id, mute });
}

/// Set whether mixer bus `bus_id` ducks when [`AudioEngineHandle::duck`] is active.
pub fn set_bus_ducks(engine: &mut AudioEngineHandle, bus_id: BusId, ducks: bool) {
    engine.send(EngineMessage::SetBusDucks { bus_id, ducks });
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
