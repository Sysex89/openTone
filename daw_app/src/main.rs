#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use egui::IconData;
use opentone_app::app::DawApp;

fn load_app_icon() -> Option<IconData> {
    // Embed the PNG at compile time so we don't depend on runtime relative paths.
    // Path is relative to this source file: daw_app/src/main.rs -> ../../resources/icon_lores.png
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
    let engine_handle = opentone_runtime::start_audio_engine();

    // Maximized, and restored to a size that fits the side panels and the full width of the
    // transport row and timeline between them.
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1500.0, 900.0])
        .with_min_inner_size([1024.0, 600.0])
        .with_maximized(true);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }
    #[allow(unused_mut)] // only changed on Linux
    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    // Files dropped from the file manager only arrive through X11 (see `platform::X11_ENV`).
    #[cfg(target_os = "linux")]
    if opentone_app::platform::x11_requested() {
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
