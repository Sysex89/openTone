//! File format crate: separates editable project representation from exported runtime format.
//! Phases: project load/save (human-readable), export build (optimized runtime structure).

pub mod version;
pub mod project;
pub mod export;
pub mod manifest;
pub mod keys;
pub mod diagnostics;
pub mod behavior;

pub use version::{ProjectFileVersion, ExportFileVersion, CURRENT_PROJECT_VERSION, CURRENT_EXPORT_VERSION};
pub use diagnostics::{ExportDiagnostic, ExportDiagnosticLevel};
