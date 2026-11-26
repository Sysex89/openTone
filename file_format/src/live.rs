//! What a running game's engine reports over its live link, for the editor to show: one
//! [`LiveSnapshot`] per line of JSON, several times a second.

use serde::{Deserialize, Serialize};

/// The engine as it is at one moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveSnapshot {
    /// The session's name.
    pub session: String,
    /// The engine's sample rate, for playheads in seconds.
    pub sample_rate: u32,
    /// The music first, then the other voices.
    pub voices: Vec<LiveVoice>,
    pub parameters: Vec<LiveParameter>,
    /// Each state group and the state it was last set to.
    pub states: Vec<(String, String)>,
    pub ducked: bool,
    /// The music's elements playing now, with the clips they chose.
    pub elements: Vec<LiveElement>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveVoice {
    /// 0 for the music.
    pub voice: u32,
    pub bank: String,
    pub cue: String,
    /// In samples at the snapshot's sample rate.
    pub playhead: u64,
    pub playing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveParameter {
    pub name: String,
    /// The value set (or the default).
    pub value: f32,
    /// The value the music reads now (on its way to `value` while it glides).
    pub now: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveElement {
    pub name: String,
    /// The names of the clips it is playing.
    pub clips: Vec<String>,
}
