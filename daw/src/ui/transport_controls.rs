use eframe::egui;
use runtime::engine::EngineMessage;
use crate::{AudioEngineHandle, state::DawState};

/// Transport controls (play, pause, stop, etc.)
pub struct TransportControls;

impl TransportControls {
    pub fn show(
        state: &mut DawState, 
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui
    ) {
        ui.horizontal(|ui| {
            // Add Track button
            if ui.button("Add Track").clicked() {
                // If a cue is selected, add layer to that cue, otherwise use legacy AddLayer
                if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
                    engine_handle.send(EngineMessage::AddLayerToCue { bank_id, cue_id });
                } else {
                    engine_handle.send(EngineMessage::AddLayer);
                }
            }
            
            // Delete Element button (only show if element is selected)
            if let Some(element_id) = state.selection.selected_element_id {
                if ui.button("Delete Element").clicked() {
                    engine_handle.send(EngineMessage::DeleteElement(element_id));
                    state.selection.selected_element_id = None;
                }
            }
            
            ui.separator();
            
            // Play/Pause button
            let play_pause_text = if engine_handle.is_playing() { "Pause" } else { "Play" };
            if ui.button(play_pause_text).clicked() {
                if engine_handle.is_playing() {
                    engine_handle.send(EngineMessage::Pause);
                } else {
                    engine_handle.send(EngineMessage::Play);
                }
            }
            
            // Stop button
            if ui.button("Stop").clicked() {
                engine_handle.send(EngineMessage::Stop);
            }
            
            // Delete Clip button (only show if clip is selected)
            if let Some(clip_id) = state.selection.selected_clip_id {
                if ui.button("Delete Clip").clicked() {
                    engine_handle.send(EngineMessage::DeleteClip(clip_id));
                    state.selection.selected_clip_id = None;
                }
            }
        });
    }
}