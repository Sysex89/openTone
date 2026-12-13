#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod cue;
pub mod info;
pub mod timeline;

pub use cue::{Cue, CueId};
pub use info::CueInfo;
pub use timeline::{
    Beat, CueRule, Enter, EnterAt, ExitAt, Jump, JumpAt, JumpTo, Leave, Marker, ParamCondition,
    SfxSettings, StingerAt, StingerSettings, TempoMarker, VoiceSteal,
};
pub use timeline::{beats, nearest_beat};
