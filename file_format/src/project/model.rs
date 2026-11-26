use crate::LoadPriority;
use crate::version::ProjectFileVersion;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: ProjectFileVersion,
    pub session: ProjectSession,
    pub ui_state: Option<UiState>,
    pub metadata: Option<ProjectMetadata>,
    pub assets: Vec<ProjectAsset>,
    pub extras: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSession {
    pub sample_rate: u32,
    pub banks: Vec<ProjectBank>,
    /// Definitions of the engine parameters conditional rules read (added in project
    /// format 1.7; older files have none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ProjectParameter>,
    /// Linear gain of everything the engine plays (added in project format 1.8).
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    /// Length of the fade when playback stops, pauses, switches cue or resumes partway
    /// through a cue, in milliseconds (added in project format 1.8).
    #[serde(default = "default_fade_ms")]
    pub fade_ms: u32,
}

/// Master volume of projects that predate it.
pub fn default_master_volume() -> f32 {
    1.0
}

/// Fade length of projects that predate it, and of new sessions.
pub fn default_fade_ms() -> u32 {
    100
}

/// An engine parameter's definition: the value it has until a game sets it, and the range
/// set values are kept in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectParameter {
    pub name: String,
    pub default: f32,
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectBank {
    pub name: String,
    pub cues: Vec<ProjectCue>,
    /// When a game loads the bank (added in project format 1.8; older banks are Essential,
    /// loaded with the export, as all banks were).
    #[serde(default = "essential")]
    pub load_priority: LoadPriority,
}

fn essential() -> LoadPriority {
    LoadPriority::Essential
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCue {
    pub name: String,
    pub layers: Vec<ProjectLayer>,
    pub loop_enabled: Option<bool>,
    pub loop_start: Option<u64>,
    pub loop_end: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectLayer {
    /// Display name (added in project format 1.5; older files omit it)
    pub name: Option<String>,
    pub elements: Vec<ProjectElement>,
    pub volume: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectElement {
    pub name: String,
    pub behavior: ElementPlaybackMode,
    pub start_time_samples: u64,
    pub duration_samples: u64,
    pub clips: Vec<ProjectClip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectClip {
    pub name: String,
    pub asset_path: String,
    pub element_offset_samples: u64,
    pub length_samples: u64,
    /// Gain in decibels; none means 0 dB.
    pub gain_db: Option<f32>,
    /// Silenced: a gain of minus infinity, which JSON cannot hold (`gain_db` is then
    /// ignored). Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ElementPlaybackMode {
    Sequential,
    RoundRobin,
    Random,
    Crossfade(CrossfadeSpec),
    Conditional(ConditionalSpec),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossfadeSpec {
    /// `"Linear"` (the default) or `"EqualPower"`.
    pub curve: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionalSpec {
    pub strategy: ConditionStrategy,
    pub rules: Vec<ConditionRule>,
    pub default_clip: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionRule {
    pub predicate: ConditionPredicate,
    pub target_clip: u32,
    pub weight: Option<f32>,
    pub priority: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "args")]
pub enum ConditionPredicate {
    Always,
    PlayheadRange { start: u64, end: u64 },
    LoopCountModulo { modulo: u32, equals: u32 },
    RandomChance { probability: f32 },
    ExternalParamCmp { key: String, op: CmpOp, value: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CmpOp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Ne,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ConditionStrategy {
    FirstMatch,
    Weighted,
    AllPass,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectAsset {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiState {
    pub last_selected_cue: Option<String>,
    pub zoom: Option<f32>,
    pub snap_enabled: Option<bool>,
    pub snap_interval_samples: Option<u64>,
    /// Values the editor's parameter controls were set to, to try out rules (added in
    /// project format 1.7). Parameters left out read their default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameter_values: BTreeMap<String, f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMetadata {
    pub title: Option<String>,
    pub version: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub created_date: Option<String>,
    pub modified_date: Option<String>,
    pub tags: Option<Vec<String>>,
}
