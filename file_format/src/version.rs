use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectFileVersion {
    pub major: u16,
    pub minor: u16,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportFileVersion {
    pub major: u16,
    pub minor: u16,
}

pub const CURRENT_PROJECT_VERSION: ProjectFileVersion = ProjectFileVersion {
    major: 1,
    minor: 14,
};
pub const CURRENT_EXPORT_VERSION: ExportFileVersion = ExportFileVersion {
    major: 10,
    minor: 0,
};
