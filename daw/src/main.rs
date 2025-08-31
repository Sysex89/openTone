#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use eframe::egui;
use runtime::{
    engine::{EngineMessage, TrackInfo, UIEvent},
    start_audio_engine, AudioEngineHandle,
};
use std::collections::HashMap;
use std::sync::Arc;

struct MyApp {
    engine_handle: AudioEngineHandle,
    is_playing: bool,
    playhead_position: u64,
    tracks: Vec<TrackInfo>,
    sample_rate: u32,
    dragging_clip: Option<(u64, egui::Vec2)>, // (clip_id, offset_in_clip_rect)
    zoom: f32, // Zoom level (pixels per second)
    view_offset_samples: i64, // Horizontal scroll position in samples
    selected_clip_id: Option<u64>,
    master_volume: f32,
    clip_volumes: HashMap<u64, f32>,
    track_volumes: HashMap<u64, f32>,
    imported_assets: Vec<String>, // Asset IDs of imported files
}

impl Default for MyApp {
    fn default() -> Self {
        let engine_handle = start_audio_engine();
        let sample_rate = engine_handle.sample_rate;
        Self {
            engine_handle,
            is_playing: false,
            playhead_position: 0,
            tracks: vec![TrackInfo { id: 0, clips: Vec::new() }],
            sample_rate,
            dragging_clip: None,
            zoom: 50.0, // Start with 50 pixels per second
            view_offset_samples: 0,
            selected_clip_id: None,
            master_volume: 0.0,
            clip_volumes: HashMap::new(),
            track_volumes: HashMap::new(),
            imported_assets: Vec::new(),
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
                UIEvent::TimelineUpdated(tracks) => {
                    if tracks.is_empty() {
                        self.tracks = vec![TrackInfo { id: 0, clips: Vec::new() }];
                    } else {
                        self.tracks = tracks;
                    }
                }
                UIEvent::VolumeUpdate { master, clips, tracks } => {
                    self.master_volume = master;
                    self.clip_volumes = clips;
                    self.track_volumes = tracks;
                }
            }
        }

        // Handle delete key press
        if let Some(clip_id) = self.selected_clip_id {
            if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
                self.engine_handle.send(EngineMessage::DeleteClip(clip_id));
                self.selected_clip_id = None; // Deselect after deletion
            }
        }

        egui::SidePanel::left("asset_tray").show(ctx, |ui| {
            ui.heading("Assets");
            ui.separator();

            for asset_id in &self.imported_assets {
                let file_name = asset_id.split('/').last().unwrap_or("");
                let item_id = egui::Id::new(("asset_drag", asset_id.as_str()));

                // This is the source of the drag. The payload is an Arc<String>.
                ui.dnd_drag_source(item_id, asset_id.clone(), |ui| {
                    ui.label(file_name);
                });
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Add Track").clicked() {
                    self.engine_handle.send(EngineMessage::AddTrack);
                }
                // The "Load Sound" button is now "Import File" in the side panel
                // if ui.button("Load Sound").clicked() { ... }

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

                ui.add_space(20.0);
                ui.label("Master:");
                let master_volume_clamped = self.master_volume.clamp(0.0, 1.0);
                let meter = egui::ProgressBar::new(master_volume_clamped)
                    .desired_width(120.0)
                    .text(format!("{:.2}", master_volume_clamped));
                ui.add(meter);
            });

            ui.separator();

            // --- TIMELINE WIDGET ---
            let track_height = 80.0;
            let timeline_height = (track_height * self.tracks.len() as f32).max(track_height);
            
            let (timeline_rect, _) = ui.allocate_exact_size(
                egui::Vec2::new(ui.available_width(), timeline_height),
                egui::Sense::click(),
            );

            // --- Handle Drop Zone ---
            let frame = egui::Frame::new().inner_margin(egui::Margin::ZERO);
            let (response, dropped_payload) = ui.dnd_drop_zone::<Arc<String>, ()>(frame, |ui| {
                // We must allocate the space for the timeline inside the drop zone
                let inner_response = ui.allocate_response(timeline_rect.size(), egui::Sense::hover());

                // This closure is for drawing the contents of the drop zone.
                ui.painter().rect_filled(timeline_rect, 0.0, egui::Color32::from_gray(40));

                // Visual cue for dropping. We check the response of the allocated area inside the drop zone.
                if inner_response.dnd_hover_payload::<Arc<String>>().is_some() {
                    ui.painter().rect_filled(timeline_rect, 0.0, egui::Color32::from_rgba_unmultiplied(80, 100, 80, 128));
                }

                // --- Zoom and Pan on the whole timeline area ---
                let timeline_interact_response = ui.interact(timeline_rect, ui.id().with("timeline_interact"), egui::Sense::drag());
                if timeline_interact_response.hovered() {
                    let scroll_delta = ui.input(|i| i.raw_scroll_delta);
                    if scroll_delta.y != 0.0 {
                        // Zoom logic
                        let old_zoom = self.zoom;
                        let zoom_factor = 1.0 - scroll_delta.y * 0.1;
                        self.zoom = (self.zoom * zoom_factor).max(10.0).min(1000.0); // Clamp zoom

                        // Zoom towards cursor
                        if let Some(mouse_pos) = timeline_interact_response.hover_pos() {
                            let mouse_x_in_widget = mouse_pos.x - timeline_rect.min.x;
                            let samples_under_mouse = self.view_offset_samples + (mouse_x_in_widget / (old_zoom / self.sample_rate as f32)) as i64;
                            self.view_offset_samples = samples_under_mouse - (mouse_x_in_widget / (self.zoom / self.sample_rate as f32)) as i64;
                        }
                    }
                }
                if timeline_interact_response.dragged_by(egui::PointerButton::Middle) {
                    let samples_per_pixel = self.sample_rate as f32 / self.zoom;
                    self.view_offset_samples -= (timeline_interact_response.drag_delta().x * samples_per_pixel) as i64;
                }
                if self.view_offset_samples < 0 {
                    self.view_offset_samples = 0;
                }

                // --- Draw Time Ruler ---
                let ruler_height = 25.0;
                let ruler_rect = egui::Rect::from_min_size(timeline_rect.min, egui::vec2(timeline_rect.width(), ruler_height));
                let ruler_response = ui.interact(ruler_rect, ui.id().with("ruler"), egui::Sense::drag());

                if ruler_response.is_pointer_button_down_on() || ruler_response.dragged() {
                    if let Some(pos) = ruler_response.hover_pos() {
                        let x_in_widget = pos.x - timeline_rect.min.x;
                        let samples_per_pixel = self.sample_rate as f32 / self.zoom;
                        let new_playhead_pos = self.view_offset_samples as f64 + (x_in_widget * samples_per_pixel) as f64;
                        if new_playhead_pos >= 0.0 {
                            self.engine_handle.send(EngineMessage::Seek(new_playhead_pos as u64));
                        }
                    }
                }

                let seconds_to_pixels = self.zoom;
                let samples_per_second = self.sample_rate as f64;
                let view_start_seconds = self.view_offset_samples as f64 / samples_per_second;
                let view_end_seconds = view_start_seconds + (timeline_rect.width() as f64 / seconds_to_pixels as f64);

                // Determine tick interval based on zoom
                let (major_tick_interval, minor_tick_interval) = if self.zoom > 150.0 {
                    (1.0, 0.25) // Major every sec, minor every 250ms
                } else if self.zoom > 50.0 {
                    (1.0, 0.5) // Major every sec, minor every 500ms
                } else if self.zoom > 15.0 {
                    (5.0, 1.0) // Major every 5s, minor every 1s
                } else {
                    (10.0, 5.0) // Major every 10s, minor every 5s
                };

                // Draw minor ticks
                let first_minor_tick = (view_start_seconds / minor_tick_interval).ceil() * minor_tick_interval;
                let mut current_tick_time = first_minor_tick;
                while current_tick_time < view_end_seconds {
                    let tick_x = timeline_rect.min.x + ((current_tick_time - view_start_seconds) * seconds_to_pixels as f64) as f32;
                    if tick_x >= timeline_rect.min.x {
                        ui.painter().line_segment(
                            [egui::pos2(tick_x, ruler_rect.top()), egui::pos2(tick_x, ruler_rect.top() + 5.0)],
                            egui::Stroke::new(1.0, egui::Color32::from_gray(100)),
                        );
                    }
                    current_tick_time += minor_tick_interval;
                }

                // Draw major ticks and labels
                let first_major_tick = (view_start_seconds / major_tick_interval).ceil() * major_tick_interval;
                let mut current_tick_time = first_major_tick;
                while current_tick_time < view_end_seconds {
                    let tick_x = timeline_rect.min.x + ((current_tick_time - view_start_seconds) * seconds_to_pixels as f64) as f32;
                     if tick_x >= timeline_rect.min.x {
                        ui.painter().line_segment(
                            [egui::pos2(tick_x, ruler_rect.top()), egui::pos2(tick_x, ruler_rect.top() + 10.0)],
                            egui::Stroke::new(1.0, egui::Color32::from_gray(150)),
                        );
                        let minutes = (current_tick_time / 60.0) as u64;
                        let seconds = (current_tick_time % 60.0) as u64;
                        ui.painter().text(
                            egui::pos2(tick_x, ruler_rect.top() + 12.0),
                            egui::Align2::CENTER_TOP,
                            format!("{:02}:{:02}", minutes, seconds),
                            egui::FontId::proportional(10.0),
                            egui::Color32::from_gray(180),
                        );
                    }
                    current_tick_time += major_tick_interval;
                }


                // --- Draw Tracks and Clips ---
                let samples_to_pixels = self.zoom / self.sample_rate as f32;

                for (track_idx, track) in self.tracks.iter().enumerate() {
                    let track_top = timeline_rect.min.y + track_idx as f32 * track_height;
                    let track_rect = egui::Rect::from_min_size(
                        egui::pos2(timeline_rect.min.x, track_top),
                        egui::vec2(timeline_rect.width(), track_height),
                    );

                    // Draw track background and separator
                    ui.painter().rect_filled(track_rect, 0.0, if track_idx % 2 == 0 { egui::Color32::from_gray(50) } else { egui::Color32::from_gray(60) });
                    ui.painter().line_segment([track_rect.left_top(), track_rect.right_top()], egui::Stroke::new(1.0, egui::Color32::from_gray(40)));

                    // Draw clips for this track
                    for clip in &track.clips {
                        let start_x = timeline_rect.min.x + (clip.start_time_samples as i64 - self.view_offset_samples) as f32 * samples_to_pixels;
                        let end_x = start_x + clip.length_samples as f32 * samples_to_pixels;
                        let clip_rect = egui::Rect::from_min_max(
                            egui::pos2(start_x, track_rect.top() + 5.0),
                            egui::pos2(end_x, track_rect.bottom() - 5.0),
                        );

                        let clip_response = ui.interact(clip_rect, ui.id().with(clip.id), egui::Sense::click_and_drag());

                        if clip_response.clicked() {
                            self.selected_clip_id = Some(clip.id);
                        }

                        if clip_response.drag_started() {
                            if let Some(pointer_pos) = clip_response.interact_pointer_pos() {
                                self.dragging_clip = Some((clip.id, pointer_pos - clip_rect.min));
                            }
                        }

                        let is_being_dragged = self.dragging_clip.as_ref().map_or(false, |(id, _)| *id == clip.id);

                        // Draw the main clip
                        let clip_color = if is_being_dragged {
                            egui::Color32::from_rgba_unmultiplied(100, 100, 150, 180)
                        } else {
                            egui::Color32::from_rgb(100, 100, 150)
                        };
                        ui.painter().rect_filled(clip_rect, 5.0, clip_color);

                        // Draw selection border
                        if self.selected_clip_id == Some(clip.id) {
                            ui.painter().rect_stroke(clip_rect, 5.0, egui::Stroke::new(2.0, egui::Color32::YELLOW), egui::StrokeKind::Middle);
                        }

                        // --- Draw Clip Volume Meter ---
                        let meter_width = 5.0;
                        let meter_rect = egui::Rect::from_min_max(
                            egui::pos2(clip_rect.right() + 2.0, clip_rect.top()),
                            egui::pos2(clip_rect.right() + 2.0 + meter_width, clip_rect.bottom()),
                        );
                        let clip_volume = self.clip_volumes.get(&clip.id).cloned().unwrap_or(0.0);
                        let clip_volume_clamped = clip_volume.clamp(0.0, 1.0);
                        let fill_height = meter_rect.height() * clip_volume_clamped;
                        let fill_rect = egui::Rect::from_min_size(
                            egui::pos2(meter_rect.left(), meter_rect.bottom() - fill_height),
                            egui::vec2(meter_rect.width(), fill_height),
                        );
                        ui.painter().rect_filled(meter_rect, 2.0, egui::Color32::from_gray(50));
                        ui.painter().rect_filled(fill_rect, 2.0, egui::Color32::GREEN);


                        ui.painter().text(
                            clip_rect.left_center() + egui::vec2(5.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &clip.name,
                            egui::FontId::proportional(14.0),
                            egui::Color32::WHITE,
                        );
                    }
                }

                // --- Handle Drag and Drop of existing clips ---
                if let Some((dragged_clip_id, drag_offset)) = self.dragging_clip {
                    if ui.input(|i| i.pointer.any_released()) {
                        if let Some(pointer_pos) = ui.input(|i| i.pointer.hover_pos()) {
                            // Determine which track was dropped on
                            let track_idx = ((pointer_pos.y - timeline_rect.top()) / track_height).floor() as usize;
                            if track_idx < self.tracks.len() {
                                let new_track_id = self.tracks[track_idx].id;

                                // Determine new start time
                                let new_x = pointer_pos.x - drag_offset.x;
                                let new_start_samples_relative = ((new_x - timeline_rect.min.x) / samples_to_pixels).round() as i64;
                                let new_start_samples = new_start_samples_relative + self.view_offset_samples;
                                let new_start_samples = if new_start_samples < 0 { 0 } else { new_start_samples as u64 };

                                self.engine_handle.send(EngineMessage::MoveClip {
                                    clip_id: dragged_clip_id,
                                    new_start_samples,
                                    new_track_id,
                                });
                            }
                        }
                        self.dragging_clip = None;
                    } else {
                        // Draw ghost clip while dragging
                        if let Some(pointer_pos) = ui.input(|i| i.pointer.hover_pos()) {
                            let mut all_clips = self.tracks.iter().flat_map(|t| &t.clips);
                            if let Some(clip) = all_clips.find(|c| c.id == dragged_clip_id) {
                                let new_x = pointer_pos.x - drag_offset.x;
                                let ghost_start_x = new_x;
                                let ghost_end_x = ghost_start_x + clip.length_samples as f32 * samples_to_pixels;
                                
                                let track_idx = ((pointer_pos.y - timeline_rect.top()) / track_height).floor() as usize;
                                if track_idx < self.tracks.len() {
                                    let track_top = timeline_rect.min.y + track_idx as f32 * track_height;
                                    let ghost_rect = egui::Rect::from_min_max(
                                        egui::pos2(ghost_start_x, track_top + 5.0),
                                        egui::pos2(ghost_end_x, track_top + track_height - 5.0),
                                    );
                                    ui.painter().rect_filled(ghost_rect, 5.0, egui::Color32::from_rgba_unmultiplied(150, 150, 200, 100));
                                }
                            }
                        }
                    }
                }

                // Draw playhead
                let playhead_x = timeline_rect.min.x + (self.playhead_position as i64 - self.view_offset_samples) as f32 * samples_to_pixels;
                ui.painter().line_segment(
                    [egui::pos2(playhead_x, timeline_rect.top()), egui::pos2(playhead_x, timeline_rect.bottom())],
                    egui::Stroke::new(2.0, egui::Color32::RED),
                );
            });

            // After the drop zone is drawn, check if a payload was dropped this frame.
            if let Some(asset_id_arc) = dropped_payload {
                // A drop happened. `dnd_drop_zone` doesn't give us the pointer position directly,
                // so we get it from the input state.
                if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                    // Determine which track was dropped on
                    let track_idx = ((pos.y - timeline_rect.top()) / track_height).floor() as usize;
                    if track_idx < self.tracks.len() {
                        let track_id = self.tracks[track_idx].id;
                        // Convert the Arc<String> payload to a String for the engine.
                        let asset_id = asset_id_arc.as_ref().clone().to_string();

                        self.engine_handle.send(EngineMessage::LoadSound {
                            track_id,
                            asset_id,
                        });
                    }
                }
            }

            // --- END TIMELINE WIDGET ---

            ui.label(format!("Playhead: {}", format_time(self.playhead_position, self.sample_rate)));
        });

        // Request a repaint to keep the playhead updated
        ctx.request_repaint();
    }
}

fn format_time(samples: u64, sample_rate: u32) -> String {
    if sample_rate == 0 {
        return "00:00:00:000".to_string();
    }
    let total_seconds = samples as f64 / sample_rate as f64;

    let hours = (total_seconds / 3600.0) as u64;
    let minutes = ((total_seconds % 3600.0) / 60.0) as u64;
    let seconds = (total_seconds % 60.0) as u64;
    let milliseconds = (total_seconds.fract() * 1000.0) as u64;

    format!(
        "{:02}:{:02}:{:02}:{:03}",
        hours, minutes, seconds, milliseconds
    )
}

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "openTone",
        options,
        Box::new(|_cc| Ok(Box::new(MyApp::default()))),
    )
}
