#[allow(clippy::module_inception)] // <name>/<name>.rs layout; items are re-exported below
pub mod element;

pub use element::{
    Clip, ClipInfo, CompiledConditional, ConditionalSwitch, CrossfadeCurve, Element, ElementInfo,
    ElementType, FallbackStanding, RuleStanding,
};
