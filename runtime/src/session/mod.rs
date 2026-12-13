pub mod bus;
pub mod info;
pub mod parameter;
#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod session;

pub mod states;

pub use bus::{
    Bus, BusId, DEFAULT_MUSIC_BUS, DEFAULT_SFX_BUS, MAX_BUSES, default_buses, linear_to_perceptual,
    perceptual_to_linear,
};
pub use info::SessionInfo;
pub use parameter::{ParameterDef, ParameterInfo};
pub use session::{GlobalSettings, Session, SessionId, unique_name};
pub use states::{Ducking, NamedState, StateGroup, StateVoice};
