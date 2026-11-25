#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod cue;
pub mod info;
pub mod trigger;

pub use cue::{Cue, CueId, PlaybackState};
pub use info::CueInfo;
pub use trigger::{CueTrigger, LoopSettings, TriggerParameters};
