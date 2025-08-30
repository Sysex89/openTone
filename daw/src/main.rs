#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use eframe::egui;
use runtime::sound::Sound;

struct MyApp {
    sound: Option<Sound>,
}

impl Default for MyApp {
    fn default() -> Self {
        let mut sound = Sound::from_wav("./resources/cello.wav").unwrap();
        sound.load().unwrap();
        Self {
            sound: Some(sound),
        }
    }
}

impl eframe::App for MyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("openTone");
            if ui.button("Play Sound").clicked() {
                if let Some(sound) = &self.sound {
                    runtime::play_sound(sound);
                }
            }
        });
    }
}

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "openTone",
        options,
        Box::new(|_cc| Ok(Box::new(MyApp::default()))),
    )
}
