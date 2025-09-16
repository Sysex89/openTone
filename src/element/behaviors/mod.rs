pub mod behavior;
pub mod sequential;
pub mod random;
pub mod conditional;
pub mod crossfade;

pub use behavior::{ElementBehavior, PlaybackContext};
pub use sequential::SequentialBehavior;
pub use random::RandomBehavior;
pub use conditional::ConditionalBehavior;
pub use crossfade::CrossfadeBehavior;