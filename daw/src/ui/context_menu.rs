use crate::utils::coordinates::snap_samples;
use crate::{
    AudioEngineHandle, ElementType,
    state::{ContextMenuState, DawState},
};
use eframe::egui;
use runtime::engine::EngineMessage;

/// Context menu for right-click operations
pub struct ContextMenu;

impl ContextMenu {
    pub fn show(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ctx: &egui::Context) {
        let mut should_close = false;

        if let Some(menu_state) = state.interaction.context_menu.clone() {
            let popup_id = egui::Id::new("context_menu");

            let response = egui::Area::new(popup_id)
                .fixed_pos(menu_state.position)
                .order(egui::Order::Foreground) // Ensure it's on top
                .interactable(true)
                .movable(false)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style())
                        .fill(egui::Color32::from_gray(50)) // Make sure it has a background
                        .show(ui, |ui| {
                            ui.set_min_width(150.0); // Ensure minimum width
                            should_close =
                                Self::show_menu_content(state, engine_handle, ui, &menu_state);
                        });
                });

            // Close menu if clicked elsewhere (but not on the initial right-click or within the menu)
            if ctx.input(|i| i.pointer.any_click() && !i.pointer.secondary_clicked()) {
                if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                    // Check if click is outside the menu area
                    if !response.response.rect.contains(pos) {
                        should_close = true;
                    }
                }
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
            if let Some(current_cue) = state.current_cue() {
                for layer in &current_cue.layers {
                    if let Some(element) =
                        layer.elements.iter().find(|e| e.id == selected_element_id)
                    {
                        current_type = element.element_type.clone();
                        break;
                    }
                }
            }

            // Element type submenu
            ui.menu_button(format!("Type: {}", current_type.name()), |ui| {
                for element_type in ElementType::all() {
                    if ui
                        .selectable_label(current_type == *element_type, element_type.name())
                        .clicked()
                    {
                        if let (Some(bank_id), Some(cue_id)) =
                            (state.current_bank_id, state.current_cue_id)
                        {
                            engine_handle.send(EngineMessage::SetElementTypeInCue {
                                bank_id,
                                cue_id,
                                element_id: selected_element_id,
                                element_type: *element_type,
                            });
                        }
                    }
                }
            });

            ui.separator();

            if ui.button("Duplicate Element").clicked() {
                if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
                {
                    engine_handle.send(EngineMessage::DuplicateElementInCue {
                        bank_id,
                        cue_id,
                        element_id: selected_element_id,
                    });
                }
                should_close = true;
            }

            if ui.button("Delete Element").clicked() {
                if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
                {
                    engine_handle.send(EngineMessage::DeleteElementInCue {
                        bank_id,
                        cue_id,
                        element_id: selected_element_id,
                    });
                }
                state.selection.selected_element_id = None;
                should_close = true;
            }
            if ui.button("Quantize Selection").clicked() {
                Self::quantize_selection(state, engine_handle);
                ui.close();
            }
        } else {
            // Context menu for empty track space
            if ui.button("Add Empty Element").clicked() {
                // Check if we're working with a selected cue
                if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
                {
                    // Working with a selected cue
                    if let Some(current_cue) = state.current_cue() {
                        if menu_state.track_index < current_cue.layers.len() {
                            let layer = &current_cue.layers[menu_state.track_index];
                            let layer_id = layer.id;
                            let element_count = layer.elements.len();

                            engine_handle.send(EngineMessage::AddElementToCue {
                                bank_id,
                                cue_id,
                                layer_id,
                                element_type: ElementType::Sequential,
                                name: format!("Element {}", element_count + 1),
                                start_time_samples: 0, // Start at beginning of timeline
                                duration_samples: state.sample_rate as u64, // 1 second for visibility
                            });
                        }
                    }
                }
                should_close = true;
            }
        }

        should_close
    }

    fn quantize_selection(state: &mut DawState, engine_handle: &mut AudioEngineHandle) {
        if !state.snap_enabled || state.snap_interval_samples == 0 {
            return;
        }
        let interval = state.snap_interval_samples;
        // Move selected elements
        if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
            if let Some(cue) = state.current_cue() {
                for layer in &cue.layers {
                    for element in &layer.elements {
                        if state.selection.selected_element_id == Some(element.id)
                            || state.selection.selected_element_ids.contains(&element.id)
                        {
                            let snapped =
                                snap_samples(element.start_time_samples as i64, interval, true)
                                    as u64;
                            if snapped != element.start_time_samples {
                                engine_handle.send(EngineMessage::MoveElementInCue {
                                    bank_id,
                                    cue_id,
                                    element_id: element.id,
                                    new_layer_id: layer.id,
                                    new_start_time_samples: snapped,
                                    new_duration_samples: element.duration_samples,
                                });
                            }
                        }
                        // Quantize clips inside selected elements or selected clip itself
                        if state.selection.selected_clip_id.is_some()
                            || state.selection.selected_element_id == Some(element.id)
                            || state.selection.selected_element_ids.contains(&element.id)
                        {
                            for clip in &element.clips {
                                if state.selection.selected_clip_id == Some(clip.id)
                                    || state.selection.selected_element_id == Some(element.id)
                                    || state.selection.selected_element_ids.contains(&element.id)
                                {
                                    let new_offset = snap_samples(
                                        clip.element_offset_samples as i64,
                                        interval,
                                        true,
                                    ) as u64;
                                    if new_offset != clip.element_offset_samples {
                                        engine_handle.send(EngineMessage::MoveClip {
                                            clip_id: clip.id,
                                            new_element_offset_samples: new_offset,
                                            new_element_id: element.id,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn open_at_position(state: &mut DawState, position: egui::Pos2, track_index: usize) {
        state.interaction.context_menu = Some(ContextMenuState {
            position,
            track_index,
        });
    }
}
