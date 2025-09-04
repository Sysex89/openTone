#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use daw::app::DawApp;

fn main() -> eframe::Result<()> {
    let engine_handle = runtime::start_audio_engine();
    
    eframe::run_native(
        "openTone",
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(DawApp::new(engine_handle)))),
    )
}