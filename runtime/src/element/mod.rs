#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod element;

pub use element::{
    Clip, ClipInfo, CompiledConditional, CrossfadeCurve, Element, ElementInfo, ElementType,
    FallbackStanding, RuleStanding,
};
