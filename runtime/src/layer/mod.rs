#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod layer;

pub use layer::{Layer, LayerId, LayerInfo};
