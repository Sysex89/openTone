use crate::{AudioEngineHandle, ui::timeline_navigation};
use daw_core::handlers::commands::{self, LoopEnd};
use daw_core::state::DawState;
use eframe::egui;

/// Transport controls (play, pause, stop, etc.)
pub struct TransportControls;

impl TransportControls {
    pub fn show(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            // Add Track button
            if ui.button("Add Track").clicked() {
                commands::add_track(state, engine_handle);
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

            let playing = engine_handle.is_playing();
            let play = lit_button(
                ui,
                if playing { "Pause" } else { "Play" },
                playing.then_some(egui::Color32::from_rgb(0, 100, 160)),
            );
            if ui.add(play).on_hover_text("Space").clicked() {
                commands::toggle_play(engine_handle);
            }
            // Lit while stopped partway, where Stop goes back to the start.
            let stopped_partway = !playing && state.playhead_position > 0;
            let stop = lit_button(
                ui,
                "Stop",
                stopped_partway.then_some(egui::Color32::from_rgb(120, 30, 30)),
            );
            if ui.add(stop).clicked() {
                commands::stop(engine_handle);
            }
            if ui
                .button("Next Pass")
                .on_hover_text(
                    "Start a new pass of every element now, as if the loop had wrapped: \
                     hear the next Sequential, Round Robin or Random choice",
                )
                .clicked()
            {
                commands::next_pass(engine_handle);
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

            let looping = state.loop_enabled;
            let loop_button = lit_button(
                ui,
                if looping { "Loop On" } else { "Loop Off" },
                looping.then_some(egui::Color32::from_rgb(0, 120, 0)),
            );
            if ui.add(loop_button).clicked() {
                commands::toggle_loop(state, engine_handle);
            }

            // Display and small adjust fields
            if state.loop_enabled {
                ui.label("Loop:");
                let mut start = state.loop_start as f64 / state.sample_rate as f64;
                let mut end = state.loop_end as f64 / state.sample_rate as f64;
                let start_resp = ui.add(egui::DragValue::new(&mut start).speed(0.1).prefix("S "));
                let end_resp = ui.add(egui::DragValue::new(&mut end).speed(0.1).prefix("E "));
                if start_resp.changed() {
                    let dragging = crate::ui::drag::drag_under_way(ui);
                    commands::set_loop_end_seconds(
                        state,
                        engine_handle,
                        LoopEnd::Start,
                        start,
                        dragging,
                    );
                }
                if end_resp.changed() {
                    let dragging = crate::ui::drag::drag_under_way(ui);
                    commands::set_loop_end_seconds(
                        state,
                        engine_handle,
                        LoopEnd::End,
                        end,
                        dragging,
                    );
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

/// A button with `text`, filled with `lit` (and its text white) when given, else drawn as
/// buttons are.
fn lit_button(ui: &egui::Ui, text: &str, lit: Option<egui::Color32>) -> egui::Button<'static> {
    let idle = &ui.style().visuals.widgets.inactive;
    let (fill, text_color) = match lit {
        Some(fill) => (fill, egui::Color32::WHITE),
        None => (idle.bg_fill, idle.fg_stroke.color),
    };
    egui::Button::new(egui::RichText::new(text).color(text_color)).fill(fill)
}
