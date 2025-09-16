use std::path::PathBuf;
use serde::{Serialize, Deserialize};

/// Metadata about the project
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMetadata {
    pub version: String,
    pub created_date: String,
    pub modified_date: String,
    pub author: String,
    pub description: String,
    pub tags: Vec<String>,
}

impl Default for ProjectMetadata {
    fn default() -> Self {
        let now = chrono::Local::now().to_rfc3339();
        Self {
            version: "0.1.0".to_string(),
            created_date: now.clone(),
            modified_date: now,
            author: String::new(),
            description: String::new(),
            tags: Vec::new(),
        }
    }
}

/// Project file structure for saving/loading
#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectFile {
    pub metadata: ProjectMetadata,
    pub session: SessionData,
}

/// Serializable session data
#[derive(Debug, Serialize, Deserialize)]
pub struct SessionData {
    pub id: u64,
    pub name: String,
    pub global_settings: GlobalSettingsData,
    pub banks: Vec<BankData>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GlobalSettingsData {
    pub master_volume: f32,
    pub sample_rate: u32,
    pub output_channels: u8,
    pub default_fade_time_ms: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BankData {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub load_priority: String,
    pub cues: Vec<CueData>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CueData {
    pub id: u64,
    pub name: String,
    pub layers: Vec<LayerData>,
    pub trigger_params: TriggerParamsData,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LayerData {
    pub id: u64,
    pub name: String,
    pub volume: f32,
    pub pan: f32,
    pub elements: Vec<ElementData>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ElementData {
    pub id: u64,
    pub name: String,
    pub element_type: String,
    pub start_time_samples: u64,
    pub duration_samples: u64,
    pub clips: Vec<ClipData>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClipData {
    pub id: u64,
    pub asset_path: PathBuf,
    pub element_offset_samples: u64,
    pub length_samples: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TriggerParamsData {
    pub volume_min: f32,
    pub volume_max: f32,
    pub pitch_min: f32,
    pub pitch_max: f32,
    pub start_delay_ms: Option<u32>,
}

impl ProjectFile {
    /// Save project to a file
    pub fn save(&self, path: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Load project from a file
    pub fn load(path: &PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        let json = std::fs::read_to_string(path)?;
        let project = serde_json::from_str(&json)?;
        Ok(project)
    }
}