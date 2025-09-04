use eframe::egui;
use crate::state::DawState;
use crate::utils::time_format::format_time;

/// Status panel showing selected item and playhead position
pub struct StatusPanel;

impl StatusPanel {
    pub fn show(state: &DawState, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                // Show selected item
                ui.label(state.get_selected_path());
                
                ui.separator();
                
                // Show playhead position
                ui.label(format!(
                    "Playhead: {}", 
                    format_time(state.playhead_position, state.sample_rate)
                ));
            });
        });
    }
}