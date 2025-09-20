use std::path::PathBuf;
use crate::{
    session::{Session, SessionId, GlobalSettings},
    bank::{BankId, BankInfo},
};

/// Information about a session for the DAW interface
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: SessionId,
    pub name: String,
    pub global_settings: GlobalSettings,
    pub project_path: Option<PathBuf>,
    pub banks: Vec<BankInfo>,
    pub loaded_bank_ids: Vec<BankId>,
    // Future global session loop (currently per-cue; placeholder for export persistence)
}

impl From<&Session> for SessionInfo {
    fn from(session: &Session) -> Self {
        Self {
            id: session.id,
            name: session.name.clone(),
            global_settings: session.global_settings.clone(),
            project_path: session.project_path.clone(),
            banks: session.banks.values().map(BankInfo::from).collect(),
            loaded_bank_ids: session.loaded_banks().to_vec(),
        }
    }
}