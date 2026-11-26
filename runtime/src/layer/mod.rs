pub mod curve;
#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod layer;

pub use curve::VolumeCurve;
pub use layer::{Layer, LayerId, LayerInfo};
