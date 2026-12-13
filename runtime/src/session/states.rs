//! Named states a game sets ("Music": explore, combat, boss), each playing a cue the composer
//! chose, so game code names situations rather than cues.

use crate::{BankId, CueId};

/// Which voice a state group's cues play on.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum StateVoice {
    /// The music (the main voice).
    #[default]
    Music,
    /// A bed of this name, started with the group's first state.
    Bed(String),
}

/// A state of a group, and the cue it plays (none: the bed stops; the music carries on).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedState {
    pub name: String,
    pub cue: Option<(BankId, CueId)>,
}

/// A set of states of which one holds at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct StateGroup {
    pub name: String,
    pub voice: StateVoice,
    pub states: Vec<NamedState>,
}

impl StateGroup {
    /// An empty group playing on the music.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            voice: StateVoice::Music,
            states: Vec::new(),
        }
    }
}

/// How the music and beds dip while the game asks (under dialogue, say).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ducking {
    /// How far down, in decibels (0 or less).
    pub depth_db: f32,
    /// How long it takes to go down, and to come back, in milliseconds.
    pub attack_ms: u32,
    pub release_ms: u32,
}

impl Default for Ducking {
    fn default() -> Self {
        Self {
            depth_db: -12.0,
            attack_ms: 150,
            release_ms: 600,
        }
    }
}

// ------- Conversion to and from the file formats -------

use opentone_format::project::model as file;

impl From<file::DuckingSettings> for Ducking {
    fn from(duck: file::DuckingSettings) -> Self {
        Self {
            depth_db: duck.depth_db.min(0.0),
            attack_ms: duck.attack_ms,
            release_ms: duck.release_ms,
        }
    }
}

impl From<Ducking> for file::DuckingSettings {
    fn from(duck: Ducking) -> Self {
        Self {
            depth_db: duck.depth_db,
            attack_ms: duck.attack_ms,
            release_ms: duck.release_ms,
        }
    }
}

impl From<&file::StateVoiceFile> for StateVoice {
    fn from(voice: &file::StateVoiceFile) -> Self {
        match voice {
            file::StateVoiceFile::Music => StateVoice::Music,
            file::StateVoiceFile::Bed(name) => StateVoice::Bed(name.clone()),
        }
    }
}

impl From<&StateVoice> for file::StateVoiceFile {
    fn from(voice: &StateVoice) -> Self {
        match voice {
            StateVoice::Music => file::StateVoiceFile::Music,
            StateVoice::Bed(name) => file::StateVoiceFile::Bed(name.clone()),
        }
    }
}
