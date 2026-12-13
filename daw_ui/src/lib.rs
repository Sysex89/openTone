//! The editor's embeddable `egui` panels, drawn over [`opentone_core`]'s state. `ui/` only draws
//! and reports what the user changed; the edits are made by `opentone_core::handlers`, and file
//! dialogs are asked of the host through `opentone_core::dialogs::FileDialogs`.
//!
//! Nothing here depends on `eframe`, `rfd`, or OS windowing: any host with an `egui` context
//! (the standalone desktop app in `daw_app`, or a game's own editor) can embed the individual
//! panes (`*_contents`) or the full standalone layout ([`app::draw_ui`]).

pub use embed::{AudioEditor, EmbedConfig};
pub use opentone_core::dialogs::{FileDialogs, FileRequest, NoDialogs};
pub use opentone_runtime::{AudioEngineHandle, ElementType, EngineMessage, LayerInfo};

// Frame driver, standalone panel layout, and embedder facade
pub mod app;
pub mod embed;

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
