#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod cue;
pub mod info;

pub use cue::{Cue, CueId};
pub use info::CueInfo;
