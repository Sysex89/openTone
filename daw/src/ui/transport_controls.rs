use crate::{AudioEngineHandle, handlers::commands, state::DawState, ui::timeline_navigation};
use eframe::egui;
use runtime::EngineMessage;

/// Transport controls (play, pause, stop, etc.)
pub struct TransportControls;

impl TransportControls {
    pub fn show(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            // Add Track button
            if ui.button("Add Track").clicked()
                && let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
            {
                engine_handle.send(EngineMessage::AddLayerToCue { bank_id, cue_id });
            }

            // Delete Element button (only show if element is selected)
            if state.selection.selected_element_id.is_some()
                && ui
                    .button("Delete Element")
                    .on_hover_text("Delete / Backspace")
                    .clicked()
            {
                commands::delete_selection(state, engine_handle);
            }

            ui.separator();

            // Play/Pause button
            let play_pause_text = if engine_handle.is_playing() {
                "Pause"
            } else {
                "Play"
            };
            let play_color_bg = if engine_handle.is_playing() {
                egui::Color32::from_rgb(0, 100, 160)
            } else {
                ui.style().visuals.widgets.inactive.bg_fill
            };
            let play_btn = egui::Button::new(egui::RichText::new(play_pause_text).color(
                if engine_handle.is_playing() {
                    egui::Color32::WHITE
                } else {
                    ui.style().visuals.widgets.inactive.fg_stroke.color
                },
            ))
            .fill(play_color_bg);
            if ui.add(play_btn).on_hover_text("Space").clicked() {
                commands::toggle_play(engine_handle);
            }

            // Stop button - highlight if not playing but playhead > 0
            let stop_highlight = !engine_handle.is_playing() && state.playhead_position > 0;
            let stop_btn =
                egui::Button::new(egui::RichText::new("Stop").color(if stop_highlight {
                    egui::Color32::WHITE
                } else {
                    ui.style().visuals.widgets.inactive.fg_stroke.color
                }))
                .fill(if stop_highlight {
                    egui::Color32::from_rgb(120, 30, 30)
                } else {
                    ui.style().visuals.widgets.inactive.bg_fill
                });
            if ui.add(stop_btn).clicked() {
                engine_handle.send(EngineMessage::Stop);
            }
            if ui
                .button("Next Pass")
                .on_hover_text(
                    "Start a new pass of every element now, as if the loop had wrapped: \
                     hear the next Sequential, Round Robin or Random choice",
                )
                .clicked()
            {
                engine_handle.send(EngineMessage::NextPass);
            }

            ui.separator();

            if ui
                .button("Fit")
                .on_hover_text("Zoom to show the whole cue")
                .clicked()
            {
                timeline_navigation::zoom_to_fit(state);
            }
            ui.toggle_value(&mut state.viewport.follow_playhead, "Follow")
                .on_hover_text("Turn the page when the playhead leaves the view");
            ui.toggle_value(&mut state.viewport.normalize_waveforms, "Normalise")
                .on_hover_text(
                    "Draw each clip's waveform scaled to its own peak, so quiet material shows \
                     its shape (the sound is unchanged)",
                );

            ui.separator();

            // Loop toggle
            let loop_label = if state.loop_enabled {
                "Loop On"
            } else {
                "Loop Off"
            };
            let loop_btn = egui::Button::new(egui::RichText::new(loop_label).color(
                if state.loop_enabled {
                    egui::Color32::WHITE
                } else {
                    ui.style().visuals.widgets.inactive.fg_stroke.color
                },
            ))
            .fill(if state.loop_enabled {
                egui::Color32::from_rgb(0, 120, 0)
            } else {
                ui.style().visuals.widgets.inactive.bg_fill
            });
            if ui.add(loop_btn).clicked() {
                state.loop_enabled = !state.loop_enabled;
                if state.loop_enabled && state.loop_end <= state.loop_start {
                    state.loop_end = state.loop_start + state.sample_rate as u64 * 4;
                }
                engine_handle.send(EngineMessage::SetLoopEnabled {
                    enabled: state.loop_enabled,
                });
                engine_handle.send(EngineMessage::SetLoopRange {
                    start: state.loop_start,
                    end: state.loop_end,
                });
            }

            // Display and small adjust fields
            if state.loop_enabled {
                ui.label("Loop:");
                let mut start = state.loop_start as f64 / state.sample_rate as f64;
                let mut end = state.loop_end as f64 / state.sample_rate as f64;
                let start_resp = ui.add(egui::DragValue::new(&mut start).speed(0.1).prefix("S "));
                let end_resp = ui.add(egui::DragValue::new(&mut end).speed(0.1).prefix("E "));
                let mut changed = false;
                if start_resp.changed() {
                    state.loop_start = (start.max(0.0) * state.sample_rate as f64) as u64;
                    if state.loop_start >= state.loop_end {
                        state.loop_end = state.loop_start + state.sample_rate as u64 / 2;
                    }
                    changed = true;
                }
                if end_resp.changed() {
                    state.loop_end = (end.max(0.0) * state.sample_rate as f64) as u64;
                    if state.loop_end <= state.loop_start {
                        state.loop_end = state.loop_start + state.sample_rate as u64 / 2;
                    }
                    changed = true;
                }
                if changed {
                    engine_handle.send(EngineMessage::SetLoopRange {
                        start: state.loop_start,
                        end: state.loop_end,
                    });
                }
            }

            // Delete Clip button (only show if clip is selected)
            if state.selection.selected_clip_id.is_some()
                && ui
                    .button("Delete Clip")
                    .on_hover_text("Delete / Backspace")
                    .clicked()
            {
                commands::delete_selection(state, engine_handle);
            }
        });
    }
}
