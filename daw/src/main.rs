#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use daw::app::DawApp;
use eframe::egui::IconData;

fn load_app_icon() -> Option<IconData> {
    // Embed the PNG at compile time so we don't depend on runtime relative paths.
    // Path is relative to this source file: daw/src/main.rs -> ../../resources/icon_lores.png
    const ICON_BYTES: &[u8] = include_bytes!("../../resources/icon_lores.png");
    match image::load_from_memory(ICON_BYTES) {
        Ok(img) => {
            let rgba_img = img.to_rgba8();
            let (width, height) = rgba_img.dimensions();
            Some(IconData {
                rgba: rgba_img.into_raw(),
                width,
                height,
            })
        }
        Err(err) => {
            eprintln!("Failed to decode window icon: {err}");
            None
        }
    }
}

fn main() -> eframe::Result<()> {
    let engine_handle = runtime::start_audio_engine();

    #[allow(unused_mut)] // only changed on Linux
    let mut native_options = eframe::NativeOptions::default();
    if let Some(icon) = load_app_icon() {
        // Configure icon using viewport builder API.
        native_options.viewport = eframe::egui::ViewportBuilder::default().with_icon(icon);
    }

    // Files dropped from the file manager only arrive through X11 (see `platform::X11_ENV`).
    #[cfg(target_os = "linux")]
    if daw::platform::x11_requested() {
        native_options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }));
    }

    eframe::run_native(
        "Regxis",
        native_options,
        Box::new(|cc| Ok(Box::new(DawApp::new(cc, engine_handle)))),
    )
}
