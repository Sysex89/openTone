#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use eframe::egui;
use runtime::{
    engine::{EngineMessage, UIEvent},
    sound::Sound,
    start_audio_engine, AudioEngineHandle,
};

struct MyApp {
    engine_handle: AudioEngineHandle,
    is_playing: bool,
    playhead_position: u64,
}

impl Default for MyApp {
    fn default() -> Self {
        Self {
            engine_handle: start_audio_engine(),
            is_playing: false,
            playhead_position: 0,
        }
    }
}

impl eframe::App for MyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Handle events from the audio engine
        for event in self.engine_handle.receive() {
            match event {
                UIEvent::UpdatePlayhead(position) => {
                    self.playhead_position = position;
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("openTone");

            if ui.button("Load Sound").clicked() {
                let sound = Sound::from_wav("./resources/cello.wav").unwrap();
                self.engine_handle.send(EngineMessage::LoadSound(sound));
            }

            let play_pause_text = if self.is_playing { "Pause" } else { "Play" };
            if ui.button(play_pause_text).clicked() {
                if self.is_playing {
                    self.engine_handle.send(EngineMessage::Pause);
                } else {
                    self.engine_handle.send(EngineMessage::Play);
                }
                self.is_playing = !self.is_playing;
            }

            if ui.button("Stop").clicked() {
                self.engine_handle.send(EngineMessage::Stop);
                self.is_playing = false;
            }

            ui.label(format!("Playhead: {}", self.playhead_position));
        });

        // Request a repaint to keep the playhead updated
        ctx.request_repaint();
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
