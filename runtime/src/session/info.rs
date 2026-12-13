use crate::{
    bank::{BankId, BankInfo},
    cue::CueId,
    session::{GlobalSettings, ParameterInfo, Session, SessionId},
};
use std::path::PathBuf;

/// Information about a session for the DAW interface
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: SessionId,
    pub name: String,
    pub global_settings: GlobalSettings,
    pub project_path: Option<PathBuf>,
    pub banks: Vec<BankInfo>,
    pub loaded_bank_ids: Vec<BankId>,
    /// The cue the engine is currently playing/editing, if any. Filled in by the engine.
    pub active_cue: Option<(BankId, CueId)>,
    /// Engine parameters the session defines or its conditional rules read, sorted by
    /// name. Filled in by the engine.
    pub parameters: Vec<ParameterInfo>,
    /// Whether there is an edit to undo / redo. Filled in by the engine.
    pub can_undo: bool,
    pub can_redo: bool,
    /// Whether the session has changed since it was last saved, loaded or created. Filled
    /// in by the engine.
    pub modified: bool,
    /// Audio files that clips use but that could not be read, sorted. Filled in by the
    /// engine.
    pub missing_files: Vec<String>,
    /// Named states a game sets.
    pub state_groups: Vec<crate::session::StateGroup>,
    /// Named mixer buses on the session.
    pub buses: Vec<crate::session::Bus>,
}

impl From<&Session> for SessionInfo {
    fn from(session: &Session) -> Self {
        Self {
            id: session.id,
            name: session.name.clone(),
            global_settings: session.global_settings.clone(),
            project_path: session.project_path.clone(),
            banks: {
                let mut banks: Vec<BankInfo> = session.banks.values().map(BankInfo::from).collect();
                banks.sort_by_key(|b| b.id);
                banks
            },
            loaded_bank_ids: session.loaded_banks().to_vec(),
            active_cue: None,
            parameters: Vec::new(),
            can_undo: false,
            can_redo: false,
            modified: false,
            missing_files: Vec::new(),
            state_groups: session.state_groups.clone(),
            buses: session.buses.clone(),
        }
    }
}
