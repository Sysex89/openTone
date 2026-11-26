use serde::{Deserialize, Serialize};

/// When a game loads a bank's audio. The editor loads every bank whatever its priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoadPriority {
    /// Loaded with the export, before `load_export` returns.
    Essential,
    /// Left unloaded until the game loads the bank (`LoadBank`) or selects one of its cues.
    OnDemand,
    /// Loaded in the background as soon as the session is handed to the engine.
    Background,
}

impl LoadPriority {
    pub const ALL: [LoadPriority; 3] = [Self::Essential, Self::OnDemand, Self::Background];

    pub fn label(self) -> &'static str {
        match self {
            Self::Essential => "Essential",
            Self::OnDemand => "On demand",
            Self::Background => "Background",
        }
    }
}
