//! The editor without its window: the state of what is on show and selected, and the
//! handlers that make every edit, build every engine message and hold the rules behind them
//! (clamps, defaults, conversions, names). Nothing here draws or depends on egui; a host
//! (the desktop app in `daw_ui`, or a game's own editor) draws the panels and calls in here.

pub use host::{EditorHost, session_catalog, tick};
pub use opentone_format::{BankCatalog, SessionCatalog, StateGroupCatalog};
pub use opentone_runtime::{AudioEngineHandle, ElementType, EngineMessage, LayerInfo};

pub mod config;
pub mod dialogs;
pub mod host;
pub mod state;
pub mod waveform;

// Event handling and business logic
pub mod handlers {
    pub mod assets;
    pub mod banks;
    pub mod clip_edit;
    pub mod commands;
    pub mod cue_edits;
    pub mod drag_drop;
    pub mod engine_events;
    pub mod mark_drag;
    pub mod parameters;
    pub mod project;
    pub mod selection;
    pub mod session;
}

// Geometry and formatting in the editor's own types
pub mod utils {
    pub mod coordinates;
    pub mod geometry;
    pub mod time_format;
}

pub mod live_client;
pub mod project_util;
pub mod recent;
