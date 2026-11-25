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
    pub manifest_hash: u64,
    pub extensions: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeBank {
    pub name: Option<String>,
    pub cue_keys: Vec<CueKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCue {
    pub key: CueKey,
    pub layers: Vec<RuntimeLayer>,
    pub max_length_samples: u64,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeLayer {
    pub elements: Vec<RuntimeElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeElement {
    pub key: ElementKey,
    pub behavior: RuntimePlaybackMode,
    pub clips: Vec<RuntimeClip>,
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeClip {
    pub key: ClipKey,
    pub asset_key: AssetKey,
    pub start_samples: u64,
    pub length_samples: u64,
    pub resample_ratio: f32,
    pub gain_db: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeAssetRef {
    pub key: AssetKey,
    pub original_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RuntimePlaybackMode {
    Sequential,
    RoundRobin,
    Random,
    Crossfade,
    Conditional,
}
