use crate::bank::{Bank, BankId};
use std::collections::HashMap;
use std::path::PathBuf;

/// Unique identifier for a session
pub type SessionId = u64;

/// Global audio settings for the entire session
#[derive(Debug, Clone)]
pub struct GlobalSettings {
    pub master_volume: f32,
    pub sample_rate: u32,
    pub output_channels: u8,
    pub default_fade_time_ms: u32,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,
            sample_rate: 48000,
            output_channels: 2,
            default_fade_time_ms: 100,
        }
    }
}

/// Represents a complete audio project/session
#[derive(Clone, Debug)]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub banks: HashMap<BankId, Bank>,
    pub global_settings: GlobalSettings,
    pub project_path: Option<PathBuf>,

    // Runtime state
    loaded_banks: Vec<BankId>,
    active_cues: Vec<(BankId, crate::cue::CueId)>,
    next_bank_id: BankId,
}

impl Session {
    /// Create a new empty session
    pub fn new(name: String) -> Self {
        Self {
            id: 0, // Will be assigned when saved
            name,
            banks: HashMap::new(),
            global_settings: GlobalSettings::default(),
            project_path: None,
            loaded_banks: Vec::new(),
            active_cues: Vec::new(),
            next_bank_id: 0,
        }
    }

    /// Load a bank into memory
    pub fn load_bank(&mut self, bank_id: BankId) -> Result<(), String> {
        if !self.banks.contains_key(&bank_id) {
            return Err(format!("Bank {} not found in session", bank_id));
        }

        if !self.loaded_banks.contains(&bank_id) {
            self.loaded_banks.push(bank_id);
            // TODO: Actually load bank assets into memory
        }
        if let Some(bank) = self.banks.get_mut(&bank_id) {
            bank.is_loaded = true;
        }

        Ok(())
    }

    /// Unload a bank from memory
    pub fn unload_bank(&mut self, bank_id: BankId) -> Result<(), String> {
        // Check if any cues from this bank are active
        if self.active_cues.iter().any(|(b, _)| *b == bank_id) {
            return Err(format!("Cannot unload bank {} - has active cues", bank_id));
        }

        self.loaded_banks.retain(|&id| id != bank_id);
        if let Some(bank) = self.banks.get_mut(&bank_id) {
            bank.is_loaded = false;
        }
        // TODO: Actually unload bank assets from memory

        Ok(())
    }

    /// Allocate a bank ID that has never been used in this session (IDs are not reused after deletion).
    pub fn allocate_bank_id(&mut self) -> BankId {
        let id = self.next_bank_id;
        self.next_bank_id += 1;
        id
    }

    /// Add a new bank to the session
    pub fn add_bank(&mut self, bank: Bank) -> BankId {
        let bank_id = bank.id;
        self.next_bank_id = self.next_bank_id.max(bank_id + 1);
        self.banks.insert(bank_id, bank);
        bank_id
    }

    /// Remove a bank from the session
    pub fn remove_bank(&mut self, bank_id: BankId) -> Result<Bank, String> {
        // First try to unload it
        self.unload_bank(bank_id)?;

        self.banks
            .remove(&bank_id)
            .ok_or_else(|| format!("Bank {} not found", bank_id))
    }

    /// Get a bank by ID
    pub fn get_bank(&self, bank_id: BankId) -> Option<&Bank> {
        self.banks.get(&bank_id)
    }

    /// Get a mutable bank by ID
    pub fn get_bank_mut(&mut self, bank_id: BankId) -> Option<&mut Bank> {
        self.banks.get_mut(&bank_id)
    }

    /// Find a bank by name
    pub fn find_bank_by_name(&self, name: &str) -> Option<&Bank> {
        self.banks.values().find(|bank| bank.name == name)
    }

    /// List all loaded banks
    pub fn loaded_banks(&self) -> &[BankId] {
        &self.loaded_banks
    }

    /// Check if a bank is loaded
    pub fn is_bank_loaded(&self, bank_id: BankId) -> bool {
        self.loaded_banks.contains(&bank_id)
    }
}
