use crate::handlers::selection::SelectionHandler;
use crate::state::DawState;
use crate::utils::colors::color_from_string;
use eframe::egui;
use std::sync::Arc;

/// Asset browser panel for importing and selecting audio files
pub struct AssetBrowser;

impl AssetBrowser {
    pub fn show(state: &mut DawState, ctx: &egui::Context) {
        egui::SidePanel::left("side_panel").show(ctx, |ui| {
            ui.heading("Assets");

            // Import File button (WAV is the only format the engine can decode)
            if ui.button("Import File").clicked() {
                if let Some(paths) = rfd::FileDialog::new()
                    .add_filter("WAV audio", &["wav", "WAV"])
                    .pick_files()
                {
                    for path in paths {
                        if let Err(msg) = Self::import(state, &path) {
                            state.status_message = Some(msg);
                        }
                    }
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
                let response = ui
                    .dnd_drag_source(item_id, Arc::new(asset_id.clone()), |ui| {
                        Self::draw_asset_item(ui, asset_id, label_text, state)
                    })
                    .response;

                if response.clicked() {
                    SelectionHandler::handle_asset_click(state, asset_id);
                }
            }
        });
    }

    /// Add a file to the asset list if the engine can play it. Returns a user-facing error otherwise.
    pub fn import(state: &mut DawState, path: &std::path::Path) -> Result<(), String> {
        runtime::asset_manager::probe_wav(path).map_err(|e| format!("Cannot import: {e}"))?;
        let asset_id = path.display().to_string();
        if !state.imported_assets.contains(&asset_id) {
            state.imported_assets.push(asset_id);
        }
        Ok(())
    }

    fn draw_asset_item(
        ui: &mut egui::Ui,
        asset_id: &str,
        label_text: &str,
        state: &DawState,
    ) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::click());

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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_accepts_wav_rejects_others_and_skips_duplicates() {
        let dir = std::env::temp_dir().join(format!("regxis_import_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("kick.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        w.write_sample(0i16).unwrap();
        w.finalize().unwrap();
        let mp3 = dir.join("song.mp3");
        std::fs::write(&mp3, b"ID3 not audio we can decode").unwrap();

        let mut state = DawState::new(48_000);
        AssetBrowser::import(&mut state, &wav).unwrap();
        AssetBrowser::import(&mut state, &wav).unwrap();
        assert_eq!(
            state.imported_assets.len(),
            1,
            "duplicates are not added twice"
        );

        let err = AssetBrowser::import(&mut state, &mp3).unwrap_err();
        assert!(err.starts_with("Cannot import"), "{err}");
        assert_eq!(state.imported_assets.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
