//! File format crate: separates editable project representation from exported runtime format.
//! Phases: project load/save (human-readable), export build (optimized runtime structure).

pub mod behavior;
pub mod catalog;
pub mod diagnostics;
pub mod export;
pub mod keys;
pub mod live;
pub mod load_priority;
pub mod project;
pub mod version;

pub use catalog::{BankCatalog, SessionCatalog, StateGroupCatalog};
pub use diagnostics::{ExportDiagnostic, ExportDiagnosticLevel};
pub use load_priority::LoadPriority;
pub use version::{
    CURRENT_EXPORT_VERSION, CURRENT_PROJECT_VERSION, ExportFileVersion, ProjectFileVersion,
};
