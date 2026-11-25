use crate::{
    bank::{Bank, BankCategory, BankId, LoadPriority},
    cue::CueInfo,
};

/// Information about a bank for the DAW interface
#[derive(Debug, Clone)]
pub struct BankInfo {
    pub id: BankId,
    pub name: String,
    pub description: String,
    pub cue_infos: Vec<CueInfo>,
    pub load_priority: LoadPriority,
    pub memory_budget: Option<usize>,
    pub is_loaded: bool,
    pub memory_usage: usize,
    pub category: Option<BankCategory>,
}

impl From<&Bank> for BankInfo {
    fn from(bank: &Bank) -> Self {
        Self {
            id: bank.id,
            name: bank.name.clone(),
            description: bank.description.clone(),
            cue_infos: {
                let mut cues: Vec<CueInfo> = bank.cues.values().map(CueInfo::from).collect();
                cues.sort_by_key(|c| c.id);
                cues
            },
            load_priority: bank.load_priority,
            memory_budget: bank.memory_budget,
            is_loaded: bank.is_loaded,
            memory_usage: bank.memory_usage,
            category: None, // TODO: Add category to Bank struct
        }
    }
}
