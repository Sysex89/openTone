pub mod curve;
pub mod effects;
#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod layer;

pub use curve::VolumeCurve;
pub use effects::{Effect, EffectKind, Follow};
pub use layer::{Layer, LayerId, LayerInfo, volume_or};
