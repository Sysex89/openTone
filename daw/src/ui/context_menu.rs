use eframe::egui;
use runtime::engine::EngineMessage;
use crate::{AudioEngineHandle, ElementType, state::{DawState, ContextMenuState}};

/// Context menu for right-click operations
pub struct ContextMenu;

impl ContextMenu {
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ctx: &egui::Context,
    ) {
        let mut should_close = false;
        
        if let Some(menu_state) = state.interaction.context_menu.clone() {
            let popup_id = egui::Id::new("context_menu");

            egui::Area::new(popup_id)
                .fixed_pos(menu_state.position)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        should_close = Self::show_menu_content(
                            state, 
                            engine_handle, 
                            ui, 
                            &menu_state
                        );
                    });
                });

            // Close menu if clicked elsewhere
            if ctx.input(|i| i.pointer.any_click()) {
                should_close = true;
            }
        }

        if should_close {
            state.interaction.context_menu = None;
        }
    }

    fn show_menu_content(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        menu_state: &ContextMenuState,
    ) -> bool {
        let mut should_close = false;

        if let Some(selected_element_id) = state.selection.selected_element_id {
            // Context menu for selected element
            
            // Find the selected element to get its current type
            let mut current_type = ElementType::Sequential;
            for track in &state.tracks {
                if let Some(element) = track.elements.iter().find(|e| e.id == selected_element_id) {
                    current_type = element.element_type.clone();
                    break;
                }
            }
            
            // Element type submenu
            ui.menu_button(format!("Type: {:?}", current_type), |ui| {
                if ui.selectable_label(matches!(current_type, ElementType::Sequential), "Sequential").clicked() {
                    engine_handle.send(EngineMessage::SetElementType { 
                        element_id: selected_element_id, 
                        element_type: ElementType::Sequential 
                    });
                    should_close = true;
                }
                if ui.selectable_label(matches!(current_type, ElementType::RoundRobin), "Round Robin").clicked() {
                    engine_handle.send(EngineMessage::SetElementType { 
                        element_id: selected_element_id, 
                        element_type: ElementType::RoundRobin 
                    });
                    should_close = true;
                }
                if ui.selectable_label(matches!(current_type, ElementType::Random), "Random").clicked() {
                    engine_handle.send(EngineMessage::SetElementType { 
                        element_id: selected_element_id, 
                        element_type: ElementType::Random 
                    });
                    should_close = true;
                }
                if ui.selectable_label(matches!(current_type, ElementType::Conditional), "Conditional").clicked() {
                    engine_handle.send(EngineMessage::SetElementType { 
                        element_id: selected_element_id, 
                        element_type: ElementType::Conditional 
                    });
                    should_close = true;
                }
                if ui.selectable_label(matches!(current_type, ElementType::Crossfade), "Crossfade").clicked() {
                    engine_handle.send(EngineMessage::SetElementType { 
                        element_id: selected_element_id, 
                        element_type: ElementType::Crossfade 
                    });
                    should_close = true;
                }
            });
            
            ui.separator();
            
            if ui.button("Duplicate Element").clicked() {
                engine_handle.send(EngineMessage::DuplicateElement(selected_element_id));
                should_close = true;
            }
            
            if ui.button("Delete Element").clicked() {
                engine_handle.send(EngineMessage::DeleteElement(selected_element_id));
                state.selection.selected_element_id = None;
                should_close = true;
            }
        } else {
            // Context menu for empty track space
            if ui.button("Add Empty Element").clicked() {
                if menu_state.track_index < state.tracks.len() {
                    let layer_id = state.tracks[menu_state.track_index].id;
                    let element_count = state.tracks[menu_state.track_index].elements.len();
                    
                    engine_handle.send(EngineMessage::AddElement {
                        layer_id,
                        element_type: ElementType::Sequential,
                        name: format!("Element {}", element_count + 1),
                        start_time_samples: 0, // Start at beginning of timeline
                        duration_samples: 0,  // Auto-size based on clips
                    });
                }
                should_close = true;
            }
        }

        should_close
    }

    pub fn open_at_position(state: &mut DawState, position: egui::Pos2, track_index: usize) {
        state.interaction.context_menu = Some(ContextMenuState {
            position,
            track_index,
        });
    }
}