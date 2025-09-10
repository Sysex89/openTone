#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use std::collections::HashMap;

use eframe::egui;
use runtime::{
    engine::{EngineMessage, UIEvent},
    AudioEngineHandle, ElementType, LayerInfo,
};
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let engine_handle = runtime::start_audio_engine();
    let _sample_rate = engine_handle.sample_rate;
    eframe::run_native(
        "openTone",
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(DawApp::new(engine_handle)))),
    )
}

struct DawApp {
    engine_handle: AudioEngineHandle,
    imported_assets: Vec<String>,
    tracks: Vec<LayerInfo>,
    playhead_position: u64,
    sample_rate: u32,
    zoom: f32, // pixels per second
    view_offset_samples: i64,
    selected_clip_id: Option<u64>,
    selected_element_id: Option<u64>,
    selected_asset_id: Option<String>,
    dragging_clip: Option<(u64, egui::Vec2)>,
    clip_volumes: HashMap<u64, f32>,
    context_menu_pos: Option<(egui::Pos2, usize)>, // Position and track index for context menu
}

impl DawApp {
    fn new(engine_handle: AudioEngineHandle) -> Self {
        Self {
            sample_rate: engine_handle.sample_rate,
            engine_handle,
            imported_assets: Vec::new(),
            tracks: vec![LayerInfo { id: 0, elements: Vec::new() }], // Start with one track
            playhead_position: 0,
            zoom: 100.0,
            view_offset_samples: 0,
            selected_clip_id: None,
            selected_element_id: None,
            selected_asset_id: None,
            dragging_clip: None,
            clip_volumes: HashMap::new(),
            context_menu_pos: None,
        }
    }

    fn handle_engine_events(&mut self) {
        while let Some(event) = self.engine_handle.receiver.pop() {
            match event {
                UIEvent::UpdatePlayhead(position) => {
                    self.playhead_position = position;
                }
                UIEvent::CueUpdated(tracks) => {
                    self.tracks = tracks;
                }
                UIEvent::VolumeUpdate { clips, .. } => {
                    self.clip_volumes = clips;
                }
            }
        }
    }
}

impl eframe::App for DawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_engine_events();

        egui::TopBottomPanel::bottom("status_panel").show(ctx, |ui| {
            let mut selected_path = "No clip selected".to_string();
            if let Some(asset_id) = &self.selected_asset_id {
                selected_path = asset_id.clone();
            } else if let Some(clip_id) = self.selected_clip_id {
                for track in &self.tracks {
                    for element in &track.elements {
                        if let Some(clip) = element.clips.iter().find(|c| c.id == clip_id) {
                            selected_path = clip.asset_id.clone();
                            break;
                        }
                    }
                    if selected_path != "No clip selected" {
                        break;
                    }
                }
            }
            ui.label(selected_path);
        });

        egui::SidePanel::left("side_panel").show(ctx, |ui| {
            ui.heading("Assets");

            if ui.button("Import File").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Audio", &["wav", "flac", "mp3"])
                    .pick_file()
                {
                    self.imported_assets.push(path.display().to_string());
                }
            }

            ui.separator();

            for asset_id in &self.imported_assets {
                let file_name = asset_id.split(|c| c == '/' || c == '\\').last().unwrap_or("");
                let label_text = file_name.trim_end_matches(".wav");

                let item_id = ui.id().with(asset_id);
                let response = ui.dnd_drag_source(item_id, Arc::new(asset_id.clone()), |ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::click());
                    let is_selected = self.selected_asset_id.as_ref() == Some(asset_id);

                    let color = color_from_string(asset_id);
                    ui.painter().rect_filled(rect, 5.0, color);
                    if is_selected {
                        ui.painter().rect_stroke(rect, 5.0, egui::Stroke::new(2.0, egui::Color32::YELLOW), egui::StrokeKind::Middle);
                    }

                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        label_text,
                        egui::FontId::proportional(14.0),
                        egui::Color32::WHITE,
                    );
                }).response;

                if response.clicked() {
                    if self.selected_asset_id.as_ref() == Some(asset_id) {
                        self.selected_asset_id = None; // Deselect if clicking the same item
                    } else {
                        self.selected_asset_id = Some(asset_id.clone());
                        self.selected_clip_id = None;
                    }
                }
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Add Track").clicked() {
                    self.engine_handle.send(EngineMessage::AddLayer);
                }
                
                if let Some(element_id) = self.selected_element_id {
                    if ui.button("Delete Element").clicked() {
                        self.engine_handle.send(EngineMessage::DeleteElement(element_id));
                        self.selected_element_id = None;
                    }
                }
                let play_pause_text = if self.engine_handle.is_playing() { "Pause" } else { "Play" };
                if ui.button(play_pause_text).clicked() {
                    if self.engine_handle.is_playing() {
                        self.engine_handle.send(EngineMessage::Pause);
                    } else {
                        self.engine_handle.send(EngineMessage::Play);
                    }
                }
                if ui.button("Stop").clicked() {
                    self.engine_handle.send(EngineMessage::Stop);
                }
                if let Some(clip_id) = self.selected_clip_id {
                    if ui.button("Delete Clip").clicked() {
                        self.engine_handle.send(EngineMessage::DeleteClip(clip_id));
                        self.selected_clip_id = None;
                    }
                }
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
            let timeline_frame = egui::Frame::default().inner_margin(0.0);
            let (response, dropped_payload) = ui.dnd_drop_zone::<Arc<String>, ()>(timeline_frame, |ui| {
                // We must allocate the space for the timeline inside the drop zone
                let inner_response = ui.allocate_response(timeline_rect.size(), egui::Sense::hover());

                // This closure is for drawing the contents of the drop zone.
                // We will do all our timeline drawing inside it.
                ui.painter().rect_filled(timeline_rect, 0.0, egui::Color32::from_gray(40));

                // Visual cue for dropping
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

                let major_tick_interval = (150.0 / seconds_to_pixels as f32) as f64;
                let minor_tick_interval = major_tick_interval / 4.0;

                let first_major_tick = (view_start_seconds / major_tick_interval).ceil() * major_tick_interval;

                for i in 0..((view_end_seconds - first_major_tick) / minor_tick_interval) as i32 {
                    let time = first_major_tick + i as f64 * minor_tick_interval;
                    let x = timeline_rect.min.x + ((time - view_start_seconds) * seconds_to_pixels as f64) as f32;

                    if x > timeline_rect.max.x {
                        break;
                    }

                    let is_major_tick = (i % 4) == 0;
                    let tick_height = if is_major_tick { 10.0 } else { 5.0 };
                    let y_start = ruler_rect.bottom() - tick_height;
                    ui.painter().line_segment(
                        [egui::pos2(x, y_start), egui::pos2(x, ruler_rect.bottom())],
                        egui::Stroke::new(1.0, egui::Color32::from_gray(120)),
                    );

                    if is_major_tick {
                        ui.painter().text(
                            egui::pos2(x + 3.0, y_start - 12.0),
                            egui::Align2::LEFT_TOP,
                            format_time_ruler(time),
                            egui::FontId::proportional(10.0),
                            egui::Color32::from_gray(150),
                        );
                    }
                }
                ui.painter().rect_stroke(ruler_rect, 0.0, egui::Stroke::new(1.0, egui::Color32::from_gray(80)), egui::StrokeKind::Middle);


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
                    
                    // Handle right-click on track for context menu
                    let track_response = ui.interact(track_rect, ui.id().with(("track", track.id)), egui::Sense::click());
                    if track_response.clicked_by(egui::PointerButton::Secondary) {
                        if let Some(click_pos) = track_response.interact_pointer_pos() {
                            self.context_menu_pos = Some((click_pos, track_idx));
                        }
                    }


                    // Draw elements and their clips for this track
                    for element in &track.elements {
                        // Draw element background (slightly different shade)
                        let element_rect = egui::Rect::from_min_size(
                            egui::pos2(timeline_rect.min.x, track_top + 5.0),
                            egui::vec2(timeline_rect.width(), track_height - 10.0),
                        );
                        let element_response = ui.interact(element_rect, ui.id().with(("element", element.id)), egui::Sense::click());
                        if element_response.clicked() {
                            self.selected_element_id = Some(element.id);
                            self.selected_clip_id = None;
                            self.selected_asset_id = None;
                        }
                        if element_response.clicked_by(egui::PointerButton::Secondary) {
                            if let Some(click_pos) = element_response.interact_pointer_pos() {
                                self.context_menu_pos = Some((click_pos, track_idx));
                                self.selected_element_id = Some(element.id);
                            }
                        }
                        let element_color = if self.selected_element_id == Some(element.id) {
                            egui::Color32::from_gray(100)
                        } else {
                            egui::Color32::from_gray(70)
                        };
                        ui.painter().rect_filled(element_rect, 3.0, element_color);
                        
                        // Draw element name
                        ui.painter().text(
                            egui::pos2(element_rect.min.x + 5.0, element_rect.min.y + 2.0),
                            egui::Align2::LEFT_TOP,
                            &element.name,
                            egui::FontId::proportional(9.0),
                            egui::Color32::LIGHT_GRAY,
                        );

                        // Draw clips for this element
                        for clip in &element.clips {
                            // Calculate absolute clip position for rendering
                            let element = &track.elements.iter().find(|e| e.id == clip.element_id).unwrap();
                            let clip_absolute_start = element.start_time_samples + clip.element_offset_samples;
                            let clip_start_x = (clip_absolute_start as i64 - self.view_offset_samples) as f32 * samples_to_pixels;
                            let clip_end_x = clip_start_x + clip.length_samples as f32 * samples_to_pixels;

                            if clip_end_x < 0.0 || clip_start_x > timeline_rect.width() {
                                continue;
                            }

                            let clip_rect = egui::Rect::from_min_max(
                                egui::pos2(timeline_rect.min.x + clip_start_x, track_top + 10.0),
                                egui::pos2(timeline_rect.min.x + clip_end_x, track_top + track_height - 10.0),
                            );

                            let clip_response = ui.interact(clip_rect, ui.id().with(clip.id), egui::Sense::click_and_drag());
                            let pointer_pos = ui.input(|i| i.pointer.interact_pos()).unwrap_or_default();

                            if clip_response.is_pointer_button_down_on() {
                                self.selected_clip_id = Some(clip.id);
                                self.selected_element_id = None;
                                self.selected_asset_id = None;
                            }

                            if clip_response.drag_started() {
                                if self.selected_clip_id == Some(clip.id) {
                                    self.dragging_clip = Some((clip.id, pointer_pos - clip_rect.min));
                                }
                            }

                            let is_being_dragged = self.dragging_clip.as_ref().map_or(false, |(id, _)| *id == clip.id);

                            let fill_color = if self.selected_clip_id == Some(clip.id) {
                                egui::Color32::from_rgb(100, 100, 150)
                            } else {
                                egui::Color32::from_rgb(80, 80, 120)
                            };
                            let stroke_color = if is_being_dragged { egui::Color32::WHITE } else { egui::Color32::BLACK };

                            ui.painter().rect_filled(clip_rect, 5.0, fill_color);
                            ui.painter().rect_stroke(clip_rect, 5.0, egui::Stroke::new(1.0, stroke_color), egui::StrokeKind::Middle);
                            ui.painter().text(
                                clip_rect.min + egui::vec2(5.0, 5.0),
                                egui::Align2::LEFT_TOP,
                                &clip.name,
                                egui::FontId::proportional(12.0),
                                egui::Color32::WHITE,
                            );
                        }
                    }
                }

                // --- Handle Drag and Drop of existing clips ---
                if let Some((dragged_clip_id, drag_offset)) = self.dragging_clip {
                    if let Some(pointer_pos) = ui.input(|i| i.pointer.interact_pos()) {
                        let new_clip_pos = pointer_pos - drag_offset;
                        let new_track_idx = ((new_clip_pos.y - timeline_rect.top()) / track_height).floor() as usize;

                        if new_track_idx < self.tracks.len() {
                            let samples_per_pixel = self.sample_rate as f32 / self.zoom;
                            let new_start_samples = self.view_offset_samples as u64 + ((new_clip_pos.x - timeline_rect.left()) * samples_per_pixel) as u64;

                            // Draw a preview of where the clip will be
                            let mut found_clip = None;
                            for track in &self.tracks {
                                for element in &track.elements {
                                    if let Some(clip) = element.clips.iter().find(|c| c.id == dragged_clip_id) {
                                        found_clip = Some(clip);
                                        break;
                                    }
                                }
                                if found_clip.is_some() {
                                    break;
                                }
                            }
                            if let Some(clip) = found_clip {
                                let preview_rect = egui::Rect::from_min_size(
                                    new_clip_pos,
                                    egui::vec2(clip.length_samples as f32 * samples_to_pixels, track_height - 10.0),
                                );
                                ui.painter().rect_stroke(preview_rect, 5.0, egui::Stroke::new(2.0, egui::Color32::YELLOW), egui::StrokeKind::Middle);
                            }

                            if ui.input(|i| i.pointer.any_released()) {
                                // For now, we'll move clips to the first element of the target layer
                                // TODO: Add more sophisticated element selection during drag
                                if let Some(first_element) = self.tracks[new_track_idx].elements.first() {
                                    // Calculate offset within target element
                                    let element_offset = if new_start_samples >= first_element.start_time_samples {
                                        new_start_samples - first_element.start_time_samples
                                    } else {
                                        0
                                    };
                                    
                                    self.engine_handle.send(EngineMessage::MoveClip {
                                        clip_id: dragged_clip_id,
                                        new_element_offset_samples: element_offset,
                                        new_element_id: first_element.id,
                                    });
                                }
                                self.dragging_clip = None;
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
                println!("[Debug] Drop detected! Payload: {:?}", asset_id_arc);
                // A drop happened. `dnd_drop_zone` doesn't give us the pointer position directly,
                // so we get it from the input state.
                if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                    println!("[Debug] Drop position: {:?}", pos);
                    // Use the rect from the drop zone's response for the calculation
                    let drop_zone_rect = response.response.rect;
                    // Determine which track was dropped on
                    let track_idx = ((pos.y - drop_zone_rect.top()) / track_height).floor() as usize;
                    println!("[Debug] Checking drop condition: track_idx={}, self.tracks.len()={}", track_idx, self.tracks.len());
                    if track_idx < self.tracks.len() {
                        let track_id = self.tracks[track_idx].id;

                        // Determine start time
                        let samples_per_pixel = self.sample_rate as f32 / self.zoom;
                        let x_in_widget = pos.x - drop_zone_rect.min.x;
                        let start_samples = self.view_offset_samples as f64 + (x_in_widget * samples_per_pixel) as f64;

                        // For drag and drop, we'll add clips to the first element of the track
                        // If no element exists, create one first
                        if self.tracks[track_idx].elements.is_empty() {
                            self.engine_handle.send(EngineMessage::AddElement {
                                layer_id: track_id,
                                element_type: ElementType::Sequential,
                                name: "Element 1".to_string(),
                                start_time_samples: start_samples as u64,
                                duration_samples: 0,
                            });
                            // Note: The actual element will be created asynchronously, 
                            // so for now we'll just skip the LoadSound - this is a limitation
                            // TODO: Queue the LoadSound to be sent after the element is created
                        } else {
                            let element_id = self.tracks[track_idx].elements[0].id;
                            println!("[Debug] Sending LoadSound: element_id={}, asset_id={}, start_samples={}", element_id, asset_id_arc, start_samples);
                            // Calculate offset within element
                            let element = &self.tracks[track_idx].elements[0];
                            let element_offset = if start_samples >= element.start_time_samples as f64 {
                                (start_samples - element.start_time_samples as f64) as u64
                            } else {
                                0
                            };
                            
                            self.engine_handle.send(EngineMessage::LoadSound {
                                element_id,
                                asset_id: asset_id_arc.to_string(),
                                element_offset_samples: element_offset,
                            });
                        }
                    }
                }
            }

            // --- END TIMELINE WIDGET ---

            // Handle context menu
            if let Some((menu_pos, track_idx)) = self.context_menu_pos {
                let popup_id = ui.id().with("context_menu");
                let mut should_close = false;
                
                egui::Area::new(popup_id)
                    .fixed_pos(menu_pos)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            if let Some(selected_element_id) = self.selected_element_id {
                                // Context menu for selected element
                                if ui.button("Duplicate Element").clicked() {
                                    self.engine_handle.send(EngineMessage::DuplicateElement(selected_element_id));
                                    should_close = true;
                                }
                                if ui.button("Delete Element").clicked() {
                                    self.engine_handle.send(EngineMessage::DeleteElement(selected_element_id));
                                    self.selected_element_id = None;
                                    should_close = true;
                                }
                            } else {
                                // Context menu for empty track space
                                if ui.button("Add Empty Element").clicked() {
                                    if track_idx < self.tracks.len() {
                                        let layer_id = self.tracks[track_idx].id;
                                        self.engine_handle.send(EngineMessage::AddElement {
                                            layer_id,
                                            element_type: ElementType::Sequential,
                                            name: format!("Element {}", self.tracks[track_idx].elements.len() + 1),
                                            start_time_samples: 0,
                                            duration_samples: 0,
                                        });
                                    }
                                    should_close = true;
                                }
                            }
                        });
                    });
                
                // Close menu if clicked elsewhere
                if ui.input(|i| i.pointer.any_click()) {
                    should_close = true;
                }
                
                if should_close {
                    self.context_menu_pos = None;
                }
            }

            ui.label(format!("Playhead: {}", format_time(self.playhead_position, self.sample_rate)));
        });

        // Request a repaint to keep the playhead updated
        ctx.request_repaint();
    }
}

fn format_time(samples: u64, sample_rate: u32) -> String {
    let total_seconds = samples as f64 / sample_rate as f64;
    let minutes = (total_seconds / 60.0).floor();
    let seconds = total_seconds % 60.0;
    format!("{:02}:{:05.2}", minutes, seconds)
}

fn format_time_ruler(time_seconds: f64) -> String {
    let minutes = (time_seconds / 60.0).floor();
    let seconds = time_seconds % 60.0;
    if minutes > 0.0 {
        format!("{}:{:02.0}", minutes, seconds)
    } else {
        format!("{:.1}", seconds)
    }
}

fn color_from_string(s: &str) -> egui::Color32 {
    use std::hash::{Hash, Hasher};
    use std::collections::hash_map::DefaultHasher;

    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    let hash = hasher.finish();

    let r = (hash >> 16) as u8;
    let g = (hash >> 8) as u8;
    let b = hash as u8;

    egui::Color32::from_rgb(r.saturating_add(50), g.saturating_add(50), b.saturating_add(50))
}
