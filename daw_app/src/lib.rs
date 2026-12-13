//! The desktop host for the editor: the `eframe` window ([`app::DawApp`]), the system's file
//! dialogs ([`dialogs::SystemDialogs`]), and platform workarounds ([`platform`]).

pub mod app;
pub mod dialogs;
pub mod platform;
