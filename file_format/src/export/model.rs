//! The runtime export: a session flattened for playback, as stored in `.otex` files.
//!
//! Sample positions are at [`RuntimeSession::sample_rate`]; the runtime rescales them to its
//! device rate when it loads the export.

use crate::LoadPriority;
use crate::keys::{AssetKey, ClipKey, CueKey, ElementKey};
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
}

/// An engine parameter's definition: the value it has until the game sets it, and the range
/// set values are kept in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeParameter {
    pub name: String,
    pub default: f32,
    pub min: f32,
    pub max: f32,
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
    /// Length of the clip, cut off at the end of its element.
    pub length_samples: u64,
    pub gain_db: f32,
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
