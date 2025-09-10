use eframe::egui;
use runtime::engine::EngineMessage;
use crate::{AudioEngineHandle, ElementType, state::{DawState, DragState}};
use crate::utils::coordinates::{y_to_track_index, pixels_to_samples};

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
            state.interaction.dragging_clip = Some(DragState {
                clip_id,
                offset: pointer_pos - clip_rect_min,
            });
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

        // Create element if none exists, otherwise use first element
        if state.tracks[track_idx].elements.is_empty() {
            engine_handle.send(EngineMessage::AddElement {
                layer_id: track_id,
                element_type: ElementType::Sequential,
                name: "Element 1".to_string(),
                start_time_samples: start_samples as u64,
                duration_samples: 0, // Auto-size based on clips
            });
            // Note: The actual element will be created asynchronously
            // TODO: Queue the LoadSound to be sent after the element is created
        } else {
            let element = &state.tracks[track_idx].elements[0];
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

                // Move to first element of target track
                // TODO: Add more sophisticated element selection during drag
                if let Some(first_element) = state.tracks[new_track_idx].elements.first() {
                    // Calculate offset within the target element
                    let element_offset = if new_start_samples >= first_element.start_time_samples as i64 {
                        (new_start_samples - first_element.start_time_samples as i64) as u64
                    } else {
                        0 // Place at beginning of element if drag is before element start
                    };
                    
                    engine_handle.send(EngineMessage::MoveClip {
                        clip_id: drag_state.clip_id,
                        new_element_offset_samples: element_offset,
                        new_element_id: first_element.id,
                    });
                }
            }
        }
        
        state.interaction.dragging_clip = None;
    }

    /// Draw drag preview
    pub fn draw_drag_preview(
        state: &DawState,
        ui: &mut egui::Ui,
        pointer_pos: egui::Pos2,
        _timeline_rect: egui::Rect,
    ) {
        if let Some(drag_state) = &state.interaction.dragging_clip {
            let new_clip_pos = pointer_pos - drag_state.offset;

            // Find the clip being dragged to get its dimensions
            for track in &state.tracks {
                for element in &track.elements {
                    if let Some(clip) = element.clips.iter().find(|c| c.id == drag_state.clip_id) {
                        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
                        let preview_rect = egui::Rect::from_min_size(
                            new_clip_pos,
                            egui::vec2(
                                clip.length_samples as f32 * samples_to_pixels,
                                state.config.track_height - 20.0
                            ),
                        );
                        ui.painter().rect_stroke(
                            preview_rect,
                            5.0,
                            egui::Stroke::new(2.0, egui::Color32::YELLOW),
                            egui::StrokeKind::Middle
                        );
                        return;
                    }
                }
            }
        }
    }
}