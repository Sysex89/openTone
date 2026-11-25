use crate::assets::AudioData;
use crate::cue::{Cue, CueId};
use crate::element::Clip;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Unique identifier for a bank
pub type BankId = u64;

/// Loading priority for banks
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoadPriority {
    /// Always loaded (e.g., UI sounds, essential game sounds)
    Essential,
    /// Load when entering a specific scene or area
    #[default]
    OnDemand,
    /// Load during idle time or in background
    Background,
    /// Streaming - load chunks as needed
    Streaming,
}

/// A bank is a collection of related cues
#[derive(Clone, Debug)]
pub struct Bank {
    pub id: BankId,
    pub name: String,
    pub description: String,
    pub cues: HashMap<CueId, Cue>,
    pub load_priority: LoadPriority,
    /// Whether the bank's audio is (being) held in memory. Clips of an unloaded bank keep
    /// their place and length but have no audio and play silence.
    pub is_loaded: bool,

    next_cue_id: CueId,
}

impl Bank {
    /// Create a new bank
    pub fn new(id: BankId, name: String, load_priority: LoadPriority) -> Self {
        Self {
            id,
            name,
            description: String::new(),
            cues: HashMap::new(),
            load_priority,
            is_loaded: false,
            next_cue_id: 0,
        }
    }

    /// Allocate a cue ID that has never been used in this bank (IDs are not reused after deletion).
    pub fn allocate_cue_id(&mut self) -> CueId {
        let id = self.next_cue_id;
        self.next_cue_id += 1;
        id
    }

    /// Add a cue to the bank
    pub fn add_cue(&mut self, cue: Cue) -> CueId {
        let cue_id = cue.id;
        self.next_cue_id = self.next_cue_id.max(cue_id + 1);
        self.cues.insert(cue_id, cue);
        cue_id
    }

    /// Remove a cue from the bank
    pub fn remove_cue(&mut self, cue_id: CueId) -> Option<Cue> {
        self.cues.remove(&cue_id)
    }

    /// Get a cue by ID
    pub fn get_cue(&self, cue_id: CueId) -> Option<&Cue> {
        self.cues.get(&cue_id)
    }

    /// Get a mutable cue by ID
    pub fn get_cue_mut(&mut self, cue_id: CueId) -> Option<&mut Cue> {
        self.cues.get_mut(&cue_id)
    }

    /// Find a cue by name
    pub fn find_cue_by_name(&self, name: &str) -> Option<&Cue> {
        self.cues.values().find(|cue| cue.name == name)
    }

    fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.cues
            .values()
            .flat_map(|cue| cue.layers.iter())
            .flat_map(|layer| layer.elements.iter())
            .flat_map(|element| element.clips.iter())
    }

    fn clips_mut(&mut self) -> impl Iterator<Item = &mut Clip> {
        self.cues
            .values_mut()
            .flat_map(|cue| cue.layers.iter_mut())
            .flat_map(|layer| layer.elements.iter_mut())
            .flat_map(|element| element.clips.iter_mut())
    }

    /// Bytes of audio the bank's clips hold in memory. Audio shared by several clips counts
    /// once (audio shared with another bank counts in both).
    pub fn memory_usage(&self) -> usize {
        let mut seen = HashSet::new();
        self.clips()
            .filter_map(|clip| clip.data.as_ref())
            .filter(|data| seen.insert(Arc::as_ptr(data)))
            .map(|data| data.memory_bytes())
            .sum()
    }

    /// Paths of the audio files whose clips have no audio in memory, each once.
    pub fn missing_audio(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.clips()
            .filter(|clip| clip.data.is_none() && seen.insert(clip.asset_id.as_str()))
            .map(|clip| clip.asset_id.clone())
            .collect()
    }

    /// Drop the audio of every clip. It is freed once nothing else uses it.
    pub fn release_audio(&mut self) {
        self.clips_mut().for_each(|clip| clip.data = None);
    }

    /// Whether any clip uses the audio file `path`.
    pub fn uses_audio(&self, path: &str) -> bool {
        self.clips().any(|clip| clip.asset_id == path)
    }

    /// Point every clip of audio file `from` at file `to` (named `name`), without audio until
    /// it is loaded. Returns whether any clip was.
    pub fn relink_audio(&mut self, from: &str, to: &str, name: &str) -> bool {
        let mut relinked = false;
        for clip in self.clips_mut().filter(|c| c.asset_id == from) {
            clip.asset_id = to.to_string();
            clip.name = name.to_string();
            clip.data = None;
            relinked = true;
        }
        relinked
    }

    /// Give `data` to every clip of `path` that has no audio. Returns whether any did.
    pub fn attach_audio(&mut self, path: &str, data: &Arc<AudioData>) -> bool {
        let mut attached = false;
        for clip in self.clips_mut() {
            if clip.data.is_none() && clip.asset_id == path {
                clip.set_data(data.clone());
                attached = true;
            }
        }
        attached
    }

    /// Get all cue names for UI display
    pub fn cue_names(&self) -> Vec<(CueId, String)> {
        self.cues
            .iter()
            .map(|(id, cue)| (*id, cue.name.clone()))
            .collect()
    }
}

/// Categories for organizing banks
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BankCategory {
    UI,
    Music,
    SFX,
    Voice,
    Ambience,
    Custom(String),
}

impl BankCategory {
    pub fn name(&self) -> &str {
        match self {
            BankCategory::UI => "UI",
            BankCategory::Music => "Music",
            BankCategory::SFX => "Sound Effects",
            BankCategory::Voice => "Voice",
            BankCategory::Ambience => "Ambience",
            BankCategory::Custom(name) => name,
        }
    }
}
