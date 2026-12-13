//! The runtime export: a session flattened for playback, as stored in `.otex` files.
//!
//! Sample positions are at [`RuntimeSession::sample_rate`]; the runtime rescales them to its
//! device rate when it loads the export.

use crate::LoadPriority;
use crate::keys::{AssetKey, ClipKey, CueKey, ElementKey};
use crate::project::model::{
    CueEnter, CueJump, CueLeave, CueMarker, CueSfx, CueStinger, CueTempo, DuckingSettings,
    EffectFollow, EffectSpec, ParameterLabels, StateVoiceFile, TrackEffect,
};
use crate::version::ExportFileVersion;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSession {
    pub version: ExportFileVersion,
    pub sample_rate: u32,
    pub banks: Vec<RuntimeBank>,
    pub cues: Vec<RuntimeCue>,
    pub assets: Vec<RuntimeAssetRef>,
    /// Linear gain of everything the engine plays.
    pub master_volume: f32,
    /// Length of the fade when playback stops, pauses, switches cue or resumes partway
    /// through a cue, in milliseconds.
    pub fade_ms: u32,
    /// Definitions of the engine parameters the cues' rules read, sorted by name.
    pub parameters: Vec<RuntimeParameter>,
    pub duck: DuckingSettings,
    pub parameter_labels: Vec<ParameterLabels>,
    pub state_groups: Vec<RuntimeStateGroup>,
    pub buses: Vec<RuntimeBus>,
}

/// A named mixer bus in a runtime export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeBus {
    pub name: String,
    pub volume: f32,
    pub mute: bool,
    pub ducks: bool,
}

/// A set of states of which one holds at a time; cues named by key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeStateGroup {
    pub name: String,
    pub voice: StateVoiceFile,
    /// Each state's name and the cue it plays.
    pub states: Vec<(String, Option<CueKey>)>,
}

/// An engine parameter's definition: the value it has until the game sets it, the range set
/// values are kept in, and how fast the music follows a value set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeParameter {
    pub name: String,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    /// Units per second the value the music reads rises at towards a higher value set (0:
    /// at once).
    pub rise: f32,
    /// Units per second it falls at towards a lower value set (0: at once).
    pub fall: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeBank {
    pub name: Option<String>,
    pub cue_keys: Vec<CueKey>,
    pub load_priority: LoadPriority,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCue {
    pub key: CueKey,
    pub name: Option<String>,
    pub layers: Vec<RuntimeLayer>,
    pub max_length_samples: u64,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
    pub markers: Vec<CueMarker>,
    pub jumps: Vec<CueJump>,
    pub leave: CueLeave,
    pub enter: CueEnter,
    pub stinger: CueStinger,
    pub rules: Vec<RuntimeCueRule>,
    pub tempo: Vec<CueTempo>,
    /// Mixer bus name this cue routes through.
    pub bus: String,
    /// Per-cue SFX playback settings.
    pub sfx: CueSfx,
}

/// How a change from a cue to a particular other cue goes; cues named by key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeCueRule {
    pub to: CueKey,
    pub leave: Option<CueLeave>,
    pub enter: Option<CueEnter>,
    pub bridge: Option<CueKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeLayer {
    /// The track name, if the export keeps names.
    pub name: Option<String>,
    pub elements: Vec<RuntimeElement>,
    pub volume: f32,
    /// -1 (left) to 1 (right).
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    /// An engine parameter the volume follows, if any.
    pub volume_curve: Option<RuntimeVolumeCurve>,
    pub effects: Vec<RuntimeEffect>,
}

/// An effect on a track, encoded without optional/internally-tagged serde attributes so
/// non-self-describing binary formats (`postcard`) can read it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeEffect {
    pub kind: RuntimeEffectSpec,
    pub enabled: bool,
    pub follow: Vec<EffectFollow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RuntimeEffectSpec {
    LowPass {
        cutoff_hz: f32,
        q: f32,
    },
    HighPass {
        cutoff_hz: f32,
        q: f32,
    },
    Eq3 {
        low_db: f32,
        mid_db: f32,
        mid_hz: f32,
        high_db: f32,
    },
    Delay {
        time_ms: f32,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        size: f32,
        damping: f32,
        mix: f32,
    },
}

impl From<&TrackEffect> for RuntimeEffect {
    fn from(effect: &TrackEffect) -> Self {
        let kind = match effect.kind {
            EffectSpec::LowPass { cutoff_hz, q } => RuntimeEffectSpec::LowPass { cutoff_hz, q },
            EffectSpec::HighPass { cutoff_hz, q } => RuntimeEffectSpec::HighPass { cutoff_hz, q },
            EffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            } => RuntimeEffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            },
            EffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            } => RuntimeEffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            },
            EffectSpec::Reverb { size, damping, mix } => {
                RuntimeEffectSpec::Reverb { size, damping, mix }
            }
        };
        Self {
            kind,
            enabled: effect.enabled,
            follow: effect.follow.clone(),
        }
    }
}

impl RuntimeEffect {
    pub fn to_track_effect(&self) -> TrackEffect {
        let kind = match self.kind {
            RuntimeEffectSpec::LowPass { cutoff_hz, q } => EffectSpec::LowPass { cutoff_hz, q },
            RuntimeEffectSpec::HighPass { cutoff_hz, q } => EffectSpec::HighPass { cutoff_hz, q },
            RuntimeEffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            } => EffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            },
            RuntimeEffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            } => EffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            },
            RuntimeEffectSpec::Reverb { size, damping, mix } => {
                EffectSpec::Reverb { size, damping, mix }
            }
        };
        TrackEffect {
            kind,
            enabled: self.enabled,
            follow: self.follow.clone(),
        }
    }
}

/// How a track's volume follows an engine parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeVolumeCurve {
    pub parameter: String,
    /// (parameter value, gain in decibels; minus infinity for silence), joined evenly in
    /// decibels.
    pub points: Vec<(f32, f32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeElement {
    pub key: ElementKey,
    /// The element's name, if the export keeps names.
    pub name: Option<String>,
    pub behavior: RuntimePlaybackMode,
    /// Position of the element on the cue's timeline.
    pub start_samples: u64,
    pub duration_samples: u64,
    pub clips: Vec<RuntimeClip>,
    /// Behavior parameters (see [`crate::behavior`]), stored in the file as JSON text.
    #[serde(with = "json_text")]
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeClip {
    pub key: ClipKey,
    pub asset_key: AssetKey,
    /// Position of the clip relative to the start of its element.
    pub element_offset_samples: u64,
    /// Where in the audio file the clip starts.
    pub source_offset_samples: u64,
    /// How much of the file the clip plays. Playback stops at the end of the element even
    /// if the clip runs past it.
    pub length_samples: u64,
    pub gain_db: f32,
    /// Fades at the clip's start and end, and their shape.
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
    pub fade_curve: crate::project::model::FadeCurve,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeAssetRef {
    pub key: AssetKey,
    /// Where the audio file is. A relative path is relative to the directory of the export
    /// file (see [`crate::export::bundle`]).
    pub path: String,
    pub original_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimePlaybackMode {
    Sequential,
    RoundRobin,
    Random,
    Crossfade,
    Conditional,
}

/// Stores an optional JSON value as text, so it survives binary formats that are not
/// self-describing.
mod json_text {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
    use serde_json::Value;

    pub fn serialize<S: Serializer>(value: &Option<Value>, s: S) -> Result<S::Ok, S::Error> {
        value.as_ref().map(Value::to_string).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|text| serde_json::from_str(&text).map_err(D::Error::custom))
            .transpose()
    }
}
