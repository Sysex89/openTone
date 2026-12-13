use crate::bank::{Bank, BankId};
use crate::session::{Bus, BusId, Ducking, MAX_BUSES, ParameterDef, StateGroup, default_buses};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// Unique identifier for a session
pub type SessionId = u64;

/// Global audio settings for the entire session
#[derive(Debug, Clone)]
pub struct GlobalSettings {
    /// Linear gain of everything the engine plays.
    pub master_volume: f32,
    pub sample_rate: u32,
    pub output_channels: u8,
    /// Length of the fade when playback stops, pauses, switches cue or resumes partway
    /// through a cue, in milliseconds. 0 cuts at once.
    pub fade_ms: u32,
    /// How the music and beds dip while the game asks.
    pub duck: Ducking,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,
            sample_rate: 48000,
            output_channels: 2,
            fade_ms: opentone_format::project::model::default_fade_ms(),
            duck: Ducking::default(),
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
    /// Definitions of engine parameters, by name. Parameters that rules read need not have
    /// one; see [`crate::session::parameter`].
    pub parameters: BTreeMap<String, ParameterDef>,
    /// Labelled values of parameters, by parameter name: what a game may set them to by
    /// name.
    pub parameter_labels: BTreeMap<String, Vec<(String, f32)>>,
    /// Named states a game sets, each playing a cue.
    pub state_groups: Vec<StateGroup>,
    /// Named mixer buses (pre-seeded with `"Music"` and `"SFX"`).
    pub buses: Vec<Bus>,
    /// The next link ID for linked elements (see [`crate::Element::link`]).
    pub next_link_id: u64,

    // Runtime state
    loaded_banks: Vec<BankId>,
    next_bank_id: BankId,
    next_bus_id: BusId,
}

impl Session {
    /// Create a new empty session
    pub fn new(name: String) -> Self {
        let buses = default_buses();
        let next_bus_id = buses.iter().map(|b| b.id + 1).max().unwrap_or(0);
        Self {
            id: 0, // Will be assigned when saved
            name,
            banks: HashMap::new(),
            global_settings: GlobalSettings::default(),
            project_path: None,
            parameters: BTreeMap::new(),
            parameter_labels: BTreeMap::new(),
            state_groups: Vec::new(),
            buses,
            next_link_id: 0,
            loaded_banks: Vec::new(),
            next_bank_id: 0,
            next_bus_id,
        }
    }

    /// Allocate a unique bus ID within this session.
    pub fn allocate_bus_id(&mut self) -> BusId {
        let id = self.next_bus_id;
        self.next_bus_id += 1;
        id
    }

    /// Replace the session's buses (e.g. when loading a project or export), seeding default
    /// `"Music"` and `"SFX"` buses if `buses` is empty, and clamping to [`MAX_BUSES`].
    pub fn set_buses(&mut self, mut buses: Vec<Bus>) {
        if buses.is_empty() {
            buses = default_buses();
        }
        buses.truncate(MAX_BUSES);
        self.next_bus_id = buses
            .iter()
            .map(|b| b.id.saturating_add(1))
            .max()
            .unwrap_or(0);
        self.buses = buses;
    }

    /// Slot index (`0..MAX_BUSES`) of the bus named `name`, falling back to `0` if not found.
    pub fn bus_slot(&self, name: &str) -> u8 {
        self.buses
            .iter()
            .position(|b| b.name == name)
            .unwrap_or(0)
            .min(MAX_BUSES - 1) as u8
    }

    /// Find a bus by name.
    pub fn find_bus(&self, name: &str) -> Option<&Bus> {
        self.buses.iter().find(|b| b.name == name)
    }

    /// Find a bus by ID.
    pub fn get_bus(&self, id: BusId) -> Option<&Bus> {
        self.buses.iter().find(|b| b.id == id)
    }

    /// Find a mutable bus by ID.
    pub fn get_bus_mut(&mut self, id: BusId) -> Option<&mut Bus> {
        self.buses.iter_mut().find(|b| b.id == id)
    }

    /// Mark a bank as loaded. Its audio is read by the engine handle (`LoadBank`), which has
    /// the loader; clips without audio stay silent until then.
    pub fn load_bank(&mut self, bank_id: BankId) -> Result<(), String> {
        let Some(bank) = self.banks.get_mut(&bank_id) else {
            return Err(format!("Bank {} not found in session", bank_id));
        };
        bank.is_loaded = true;
        if !self.loaded_banks.contains(&bank_id) {
            self.loaded_banks.push(bank_id);
        }
        Ok(())
    }

    /// Unload a bank: its clips let go of their audio, which is freed unless something else
    /// (a clip of another bank) still uses it.
    pub fn unload_bank(&mut self, bank_id: BankId) -> Result<(), String> {
        let Some(bank) = self.banks.get_mut(&bank_id) else {
            return Err(format!("Bank {} not found in session", bank_id));
        };
        bank.is_loaded = false;
        bank.release_audio();
        self.loaded_banks.retain(|&id| id != bank_id);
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
        self.loaded_banks.retain(|&id| id != bank_id);
        if bank.is_loaded {
            self.loaded_banks.push(bank_id);
        }
        self.banks.insert(bank_id, bank);
        bank_id
    }

    /// Remove a bank from the session
    pub fn remove_bank(&mut self, bank_id: BankId) -> Result<Bank, String> {
        self.loaded_banks.retain(|&id| id != bank_id);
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
        // Several of that name: the first (lowest ID), whatever the map's order.
        self.banks
            .values()
            .filter(|bank| bank.name == name)
            .min_by_key(|bank| bank.id)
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

/// `wanted` if `taken` says it is free, else `"{wanted} 2"`, `"{wanted} 3"` and so on: the
/// first that is. Games find banks, cues, state groups and states by name, and the first
/// of a name wins, so the engine gives none of them a name already taken.
pub fn unique_name(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_string();
    }
    (2..)
        .map(|n| format!("{wanted} {n}"))
        .find(|name| !taken(name))
        .expect("some number is free")
}
