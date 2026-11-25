use crate::cue::{Cue, CueId};
use std::collections::HashMap;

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
    pub memory_budget: Option<usize>, // Max memory in bytes

    // Runtime state
    pub is_loaded: bool,
    pub memory_usage: usize,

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
            memory_budget: None,
            is_loaded: false,
            memory_usage: 0,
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

    /// Check if bank can be loaded within memory budget
    pub fn can_load(&self) -> bool {
        match self.memory_budget {
            Some(budget) => self.memory_usage <= budget,
            None => true,
        }
    }

    /// Calculate total memory usage (estimated)
    pub fn calculate_memory_usage(&self) -> usize {
        // This would calculate actual memory usage based on loaded assets
        // For now, return a placeholder
        self.cues.len() * 1024 * 1024 // 1MB per cue estimate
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
