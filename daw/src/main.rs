#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use eframe::egui;
use runtime::{
    engine::{ClipInfo, EngineMessage, UIEvent},
    start_audio_engine, AudioEngineHandle,
};

struct MyApp {
    engine_handle: AudioEngineHandle,
    is_playing: bool,
    playhead_position: u64,
    clips: Vec<ClipInfo>,
    sample_rate: u32, // Add sample rate to the UI state
}

impl Default for MyApp {
    fn default() -> Self {
        let engine_handle = start_audio_engine();
        let sample_rate = engine_handle.sample_rate;
        Self {
            engine_handle,
            is_playing: false,
            playhead_position: 0,
            clips: Vec::new(),
            sample_rate,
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
                UIEvent::ClipsUpdated(clips) => {
                    self.clips = clips;
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("openTone");

            ui.horizontal(|ui| {
                if ui.button("Load Sound").clicked() {
                    self.engine_handle.send(EngineMessage::LoadSound("./resources/cello.wav".to_string()));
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
            });

            ui.separator();

            // --- TIMELINE WIDGET ---
            let timeline_height = 100.0;
            let (response, painter) = ui.allocate_painter(
                egui::Vec2::new(ui.available_width(), timeline_height),
                egui::Sense::hover(),
            );

            let rect = response.rect;
            painter.rect_filled(rect, 0.0, egui::Color32::from_gray(40));

            // Conversion factors
            let seconds_to_pixels = 50.0;
            let samples_to_seconds = 1.0 / self.sample_rate as f32;
            let samples_to_pixels = samples_to_seconds * seconds_to_pixels;

            // Draw clips
            for clip in &self.clips {
                let start_x = rect.min.x + clip.start_time_samples as f32 * samples_to_pixels;
                let end_x = start_x + clip.length_samples as f32 * samples_to_pixels;
                let clip_rect = egui::Rect::from_min_max(
                    egui::pos2(start_x, rect.min.y + 5.0),
                    egui::pos2(end_x, rect.max.y - 5.0),
                );
                painter.rect_filled(clip_rect, 5.0, egui::Color32::from_rgb(100, 100, 150));
                painter.text(
                    clip_rect.left_center() + egui::vec2(5.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &clip.name,
                    egui::FontId::proportional(14.0),
                    egui::Color32::WHITE,
                );
            }

            // Draw playhead
            let playhead_x = rect.min.x + self.playhead_position as f32 * samples_to_pixels;
            painter.line_segment(
                [egui::pos2(playhead_x, rect.top()), egui::pos2(playhead_x, rect.bottom())],
                egui::Stroke::new(2.0, egui::Color32::RED),
            );
            // --- END TIMELINE WIDGET ---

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
