pub mod info;
#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod session;

pub use info::SessionInfo;
pub use session::{GlobalSettings, Session, SessionId};
