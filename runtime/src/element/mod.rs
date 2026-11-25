#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod element;

pub use element::{Clip, ClipInfo, CrossfadeCurve, Element, ElementInfo, ElementType};
