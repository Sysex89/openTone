#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod cue;
pub mod info;
pub mod timeline;

pub use cue::{Cue, CueId};
pub use info::CueInfo;
pub use timeline::{EnterAt, ExitAt, Jump, JumpAt, JumpTo, Marker, ParamCondition};
