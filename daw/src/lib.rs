// Re-export commonly used types
pub use runtime::{AudioEngineHandle, ElementType, EngineMessage, LayerInfo};

// Core application modules
pub mod app;
pub mod config;
pub mod platform;
pub mod state;
pub mod waveform;

// UI component modules
pub mod ui {
    pub mod asset_browser;
    pub mod bank_browser;
    pub mod colors;
    pub mod context_menu;
    pub mod curve_editor;
    pub mod drag;
    pub mod game_panel;
    pub mod geometry;
    pub mod icons;
    pub mod inspector;
    pub mod name_field;
    pub mod shortcuts;
    pub mod states_panel;
    pub mod status_panel;
    pub mod theme;
    pub mod timeline;
    pub mod timeline_marks;
    pub mod timeline_navigation;
    pub mod track_headers;
    pub mod transport_controls;
    pub mod unsaved_prompt;
}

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

// Utility modules
pub mod utils {
    pub mod coordinates;
    pub mod geometry;
    pub mod time_format;
}

// Project utilities (serialization helpers)
pub mod live_client;
pub mod project_util;
pub mod recent;
