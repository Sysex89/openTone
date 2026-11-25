use std::sync::Arc;
use eframe::egui;
use crate::state::DawState;
use crate::handlers::selection::SelectionHandler;
use crate::utils::colors::color_from_string;

/// Asset browser panel for importing and selecting audio files
pub struct AssetBrowser;

impl AssetBrowser {
    pub fn show(state: &mut DawState, ctx: &egui::Context) {
        egui::SidePanel::left("side_panel").show(ctx, |ui| {
            ui.heading("Assets");

            // Import File button
            if ui.button("Import File").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Audio", &["wav", "flac", "mp3"])
                    .pick_file()
                {
                    state.imported_assets.push(path.display().to_string());
                }
            }

            ui.separator();

            // Asset list with drag and drop
            for asset_id in &state.imported_assets.clone() {
                let file_name = asset_id
                    .split(|c| c == '/' || c == '\\')
                    .last()
                    .unwrap_or("");
                let label_text = file_name.trim_end_matches(".wav");

                let item_id = ui.id().with(asset_id);
                let response = ui.dnd_drag_source(
                    item_id, 
                    Arc::new(asset_id.clone()), 
                    |ui| {
                        Self::draw_asset_item(ui, asset_id, label_text, state)
                    }
                ).response;

                if response.clicked() {
                    SelectionHandler::handle_asset_click(state, asset_id);
                }
            }
        });
    }

    fn draw_asset_item(
        ui: &mut egui::Ui,
        asset_id: &str,
        label_text: &str,
        state: &DawState,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 40.0),
            egui::Sense::click()
        );
        
        let is_selected = state.selection.selected_asset_id.as_deref() == Some(asset_id);
        let color = color_from_string(asset_id);
        
        ui.painter().rect_filled(rect, 5.0, color);
        
        if is_selected {
            ui.painter().rect_stroke(
                rect,
                5.0,
                egui::Stroke::new(2.0_f32, egui::Color32::YELLOW),
                egui::StrokeKind::Middle,
            );
        }

        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label_text,
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );

        response
    }
}