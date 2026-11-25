// Re-export commonly used types
pub use runtime::{AudioEngineHandle, ElementType, LayerInfo, EngineMessage};

// Core application modules
pub mod app;
pub mod state;
pub mod config;

// UI component modules
pub mod ui {
    pub mod timeline;
    pub mod asset_browser;
    pub mod status_panel;
    pub mod transport_controls;
    pub mod context_menu;
    pub mod bank_browser;
    pub mod layer_mixer;
}

// Event handling and business logic
pub mod handlers {
    pub mod engine_events;
    pub mod drag_drop;
    pub mod selection;
}

// Utility modules
pub mod utils {
    pub mod time_format;
    pub mod colors;
    pub mod coordinates;
}

// Project utilities (serialization helpers)
pub mod project_util;