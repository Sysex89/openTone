//! The editor's egui panels, drawn over [`daw_core`]'s state, and the desktop app that hosts
//! them. `ui/` only draws and reports what the user changed; the edits are made by
//! `daw_core::handlers`.

pub use runtime::{AudioEngineHandle, ElementType, EngineMessage, LayerInfo};

// The app shell: the window, and what the platform tells it
pub mod app;
pub mod dialogs;
pub mod platform;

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
