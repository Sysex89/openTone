#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod element;

pub use element::{ClipInfo, Element, ElementInfo, ElementType, SoundClip};
