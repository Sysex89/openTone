use eframe::egui;
use runtime::engine::EngineMessage;
use crate::{AudioEngineHandle, ElementType, state::{DawState, ClipDragState, ElementDragState, ElementResizeState}};
use crate::utils::coordinates::{y_to_track_index, pixels_to_samples, find_element_at_position, ElementEdge};

/// Handle drag and drop operations
pub struct DragDropHandler;

impl DragDropHandler {
    /// Start dragging a clip
    pub fn start_clip_drag(
        state: &mut DawState,
        clip_id: u64,
        pointer_pos: egui::Pos2,
        clip_rect_min: egui::Pos2,
    ) {
        if state.selection.selected_clip_id == Some(clip_id) {
            state.interaction.dragging_clip = Some(ClipDragState {
                clip_id,
                offset: pointer_pos - clip_rect_min,
                lane: 0,
                total_lanes: 1,
            });
        }
    }
    
    /// Start dragging a clip with lane information
    pub fn start_clip_drag_with_lane(
        state: &mut DawState,
        clip_id: u64,
        pointer_pos: egui::Pos2,
        clip_rect_min: egui::Pos2,
        lane: usize,
        total_lanes: usize,
    ) {
        if state.selection.selected_clip_id == Some(clip_id) {
            state.interaction.dragging_clip = Some(ClipDragState {
                clip_id,
                offset: pointer_pos - clip_rect_min,
                lane,
                total_lanes,
            });
        }
    }

    /// Start dragging an element (handles multi-selection)
    pub fn start_element_drag(
        state: &mut DawState,
        element_id: u64,
        pointer_pos: egui::Pos2,
        element_rect_min: egui::Pos2,
    ) {
        // Check if this element is part of the current selection
        if state.selection.selected_element_id == Some(element_id) || 
           state.selection.selected_element_ids.contains(&element_id) {
            
            // Find the element's current layer for tracking
            let original_layer_id = state.tracks.iter()
                .find(|track| track.elements.iter().any(|e| e.id == element_id))
                .map(|track| track.id)
                .unwrap_or(0);
                
            state.interaction.dragging_element = Some(ElementDragState {
                element_id, // The primary element being dragged
                offset: pointer_pos - element_rect_min,
                original_layer_id,
            });
        }
    }

    /// Start resizing an element
    pub fn start_element_resize(
        state: &mut DawState,
        element_id: u64,
        edge: ElementEdge,
    ) {
        if state.selection.selected_element_id == Some(element_id) {
            // Find the element to get its current dimensions
            for track in &state.tracks {
                for element in &track.elements {
                    if element.id == element_id {
                        state.interaction.resizing_element = Some(ElementResizeState {
                            element_id,
                            edge,
                            original_start_samples: element.start_time_samples,
                            original_duration_samples: element.duration_samples,
                        });
                        return;
                    }
                }
            }
        }
    }

    /// Handle asset drop onto timeline
    pub fn handle_asset_drop(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        asset_id: &str,
        drop_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        let track_idx = y_to_track_index(drop_pos.y, timeline_rect, state.config.track_height);
        
        if track_idx >= state.tracks.len() {
            return;
        }

        let track_id = state.tracks[track_idx].id;
        let x_in_widget = drop_pos.x - timeline_rect.min.x;
        let start_samples = state.viewport.view_offset_samples + 
            pixels_to_samples(x_in_widget, state.viewport.zoom, state.sample_rate);

        // Get the current layers (from cue or legacy tracks)
        let layers = if let Some(current_cue) = state.current_cue() {
            &current_cue.layers
        } else {
            &state.tracks
        };

        // Create element if none exists, otherwise use first element
        if track_idx < layers.len() && layers[track_idx].elements.is_empty() {
            // Check if we're working with a selected cue or legacy tracks
            if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
                engine_handle.send(EngineMessage::AddElementToCue {
                    bank_id,
                    cue_id,
                    layer_id: track_id,
                    element_type: ElementType::Sequential,
                    name: "Element 1".to_string(),
                    start_time_samples: start_samples as u64,
                    duration_samples: 48000, // 1 second for visibility
                });
            } else {
                engine_handle.send(EngineMessage::AddElement {
                    layer_id: track_id,
                    element_type: ElementType::Sequential,
                    name: "Element 1".to_string(),
                    start_time_samples: start_samples as u64,
                    duration_samples: 48000, // 1 second for visibility
                });
            }
            // Note: The actual element will be created asynchronously
            // TODO: Queue the LoadSound to be sent after the element is created
        } else if track_idx < layers.len() && !layers[track_idx].elements.is_empty() {
            let element = &layers[track_idx].elements[0];
            let element_id = element.id;
            // Calculate offset within element: drop position - element start
            let element_offset = if start_samples >= element.start_time_samples as i64 {
                (start_samples - element.start_time_samples as i64) as u64
            } else {
                0 // Clip starts at beginning of element if drop is before element start
            };
            
            engine_handle.send(EngineMessage::LoadSound {
                element_id,
                asset_id: asset_id.to_string(),
                element_offset_samples: element_offset,
            });
        }
    }

    /// Handle clip drag completion
    pub fn complete_clip_drag(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        new_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(drag_state) = &state.interaction.dragging_clip {
            let new_clip_pos = new_pos - drag_state.offset;
            let new_track_idx = y_to_track_index(
                new_clip_pos.y,
                timeline_rect,
                state.config.track_height
            );

            if new_track_idx < state.tracks.len() {
                let x_pos = new_clip_pos.x - timeline_rect.left();
                let new_start_samples = state.viewport.view_offset_samples + 
                    pixels_to_samples(x_pos, state.viewport.zoom, state.sample_rate);

                // Smart element selection: find which element the clip is dropped onto
                let target_track = &state.tracks[new_track_idx];
                
                // Find element at the drop position
                if let Some(target_element_id) = find_element_at_position(new_start_samples as u64, target_track) {
                    // Find the target element to calculate offset
                    if let Some(target_element) = target_track.elements.iter().find(|e| e.id == target_element_id) {
                        let element_offset = if new_start_samples >= target_element.start_time_samples as i64 {
                            (new_start_samples - target_element.start_time_samples as i64) as u64
                        } else {
                            0 // Place at beginning of element if drag is before element start
                        };
                        
                        engine_handle.send(EngineMessage::MoveClip {
                            clip_id: drag_state.clip_id,
                            new_element_offset_samples: element_offset,
                            new_element_id: target_element_id,
                        });
                    }
                } else {
                    // No element at drop position - create a new element or use first element as fallback
                    if let Some(first_element) = target_track.elements.first() {
                        let element_offset = if new_start_samples >= first_element.start_time_samples as i64 {
                            (new_start_samples - first_element.start_time_samples as i64) as u64
                        } else {
                            0
                        };
                        
                        engine_handle.send(EngineMessage::MoveClip {
                            clip_id: drag_state.clip_id,
                            new_element_offset_samples: element_offset,
                            new_element_id: first_element.id,
                        });
                    }
                }
            }
        }
        
        state.interaction.dragging_clip = None;
    }

    /// Handle element drag completion
    pub fn complete_element_drag(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        new_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(drag_state) = &state.interaction.dragging_element {
            let new_element_pos = new_pos - drag_state.offset;
            let new_track_idx = y_to_track_index(
                new_element_pos.y,
                timeline_rect,
                state.config.track_height
            );

            let x_pos = new_element_pos.x - timeline_rect.left();
            let new_start_samples = state.viewport.view_offset_samples + 
                pixels_to_samples(x_pos, state.viewport.zoom, state.sample_rate);

            let primary_element_id = drag_state.element_id;

            // Find the primary element's original position and track
            let mut primary_element_original_start = 0u64;
            let mut primary_element_original_track_idx = 0usize;
            
            for (track_idx, track) in state.tracks.iter().enumerate() {
                for element in &track.elements {
                    if element.id == primary_element_id {
                        primary_element_original_start = element.start_time_samples;
                        primary_element_original_track_idx = track_idx;
                        break;
                    }
                }
            }

            // Calculate deltas
            let time_delta = new_start_samples - primary_element_original_start as i64;
            let track_delta = new_track_idx as i32 - primary_element_original_track_idx as i32;

            // Move all selected elements with their individual deltas applied
            for &element_id in &state.selection.selected_element_ids {
                for (track_idx, track) in state.tracks.iter().enumerate() {
                    for element in &track.elements {
                        if element.id == element_id {
                            // Calculate new position for this specific element
                            let element_new_start = (element.start_time_samples as i64 + time_delta).max(0) as u64;
                            
                            // Calculate new track for this specific element
                            let element_new_track_idx = (track_idx as i32 + track_delta)
                                .max(0)
                                .min(state.tracks.len() as i32 - 1) as usize;
                            let element_new_layer_id = state.tracks[element_new_track_idx].id;
                            
                            engine_handle.send(EngineMessage::MoveElement {
                                element_id,
                                new_layer_id: element_new_layer_id,
                                new_start_time_samples: element_new_start,
                                new_duration_samples: element.duration_samples,
                            });
                            break;
                        }
                    }
                }
            }
        }
        
        state.interaction.dragging_element = None;
    }

    /// Handle element resize completion
    pub fn complete_element_resize(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        mouse_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(resize_state) = &state.interaction.resizing_element {
            let x_pos = mouse_pos.x - timeline_rect.left();
            let new_position_samples = state.viewport.view_offset_samples + 
                pixels_to_samples(x_pos, state.viewport.zoom, state.sample_rate);

            let element_id = resize_state.element_id;
            let original_start = resize_state.original_start_samples as i64;
            let original_duration = resize_state.original_duration_samples;

            let (new_start_samples, new_duration_samples) = match resize_state.edge {
                ElementEdge::Left => {
                    // Resizing left edge: change start position and adjust duration
                    let new_start = new_position_samples.max(0) as u64;
                    let original_end = original_start + original_duration as i64;
                    let new_duration = (original_end - new_start as i64).max(1000) as u64; // Min 1000 samples
                    (new_start, new_duration)
                }
                ElementEdge::Right => {
                    // Resizing right edge: keep start position, change duration
                    let new_end = new_position_samples.max(original_start + 1000); // Min size
                    let new_duration = (new_end - original_start).max(1000) as u64;
                    (resize_state.original_start_samples, new_duration)
                }
            };

            engine_handle.send(EngineMessage::MoveElement {
                element_id,
                new_layer_id: state.tracks.iter()
                    .find(|track| track.elements.iter().any(|e| e.id == element_id))
                    .map(|track| track.id)
                    .unwrap_or(0),
                new_start_time_samples: new_start_samples,
                new_duration_samples: new_duration_samples,
            });
        }
        
        state.interaction.resizing_element = None;
    }

    /// Draw drag preview
    pub fn draw_drag_preview(
        state: &DawState,
        ui: &mut egui::Ui,
        pointer_pos: egui::Pos2,
        _timeline_rect: egui::Rect,
    ) {
        // Draw clip drag preview
        if let Some(drag_state) = &state.interaction.dragging_clip {
            let new_clip_pos = pointer_pos - drag_state.offset;

            // Find the clip being dragged to get its dimensions
            for track in &state.tracks {
                for element in &track.elements {
                    if let Some(clip) = element.clips.iter().find(|c| c.id == drag_state.clip_id) {
                        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
                        
                        // Calculate height based on lanes
                        let clip_height = if drag_state.total_lanes > 1 {
                            (state.config.track_height - 20.0) / drag_state.total_lanes as f32
                        } else {
                            state.config.track_height - 20.0
                        };
                        
                        let preview_rect = egui::Rect::from_min_size(
                            new_clip_pos,
                            egui::vec2(
                                clip.length_samples as f32 * samples_to_pixels,
                                clip_height
                            ),
                        );
                        ui.painter().rect_stroke(
                            preview_rect,
                            5.0,
                            egui::Stroke::new(2.0, egui::Color32::YELLOW),
                            egui::StrokeKind::Middle
                        );
                        
                        // Show lane indicator if multiple lanes
                        if drag_state.total_lanes > 1 {
                            ui.painter().text(
                                preview_rect.left_top() + egui::vec2(5.0, 5.0),
                                egui::Align2::LEFT_TOP,
                                format!("Lane {}/{}", drag_state.lane + 1, drag_state.total_lanes),
                                egui::FontId::proportional(10.0),
                                egui::Color32::YELLOW,
                            );
                        }
                        return;
                    }
                }
            }
        }

        // Draw element drag preview
        if let Some(drag_state) = &state.interaction.dragging_element {
            let new_element_pos = pointer_pos - drag_state.offset;

            // Find the element being dragged to get its dimensions
            for track in &state.tracks {
                for element in &track.elements {
                    if element.id == drag_state.element_id {
                        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
                        let element_width = if element.duration_samples == 0 {
                            200.0 // Default width for auto-sized elements
                        } else {
                            element.duration_samples as f32 * samples_to_pixels
                        };
                        
                        let preview_rect = egui::Rect::from_min_size(
                            new_element_pos,
                            egui::vec2(element_width, state.config.track_height - 10.0),
                        );
                        
                        ui.painter().rect_stroke(
                            preview_rect,
                            3.0,
                            egui::Stroke::new(2.0, egui::Color32::LIGHT_BLUE),
                            egui::StrokeKind::Middle
                        );
                        return;
                    }
                }
            }
        }
    }
}