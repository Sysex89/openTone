use crate::handlers::selection::SelectionHandler;
use crate::state::DawState;
use crate::ui::icons::Icon;
use crate::utils::colors::color_from_string;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What importing a batch of files did, for the status bar.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub already_listed: usize,
    /// Names of files that are not audio the engine can play.
    pub refused: Vec<String>,
}

impl ImportReport {
    pub fn message(&self) -> String {
        let mut parts = Vec::new();
        if self.added > 0 || (self.already_listed == 0 && self.refused.is_empty()) {
            parts.push(match self.added {
                0 => "No WAV files to import".to_string(),
                n => format!("Imported {n} file(s)"),
            });
        }
        if self.already_listed > 0 {
            parts.push(format!("{} already in Assets", self.already_listed));
        }
        if !self.refused.is_empty() {
            let mut names = self
                .refused
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if self.refused.len() > 3 {
                names.push_str(", …");
            }
            parts.push(format!(
                "{} not WAV audio this can play: {names}",
                self.refused.len()
            ));
        }
        parts.join("; ")
    }
}

/// Add files to the asset list. A folder adds the `.wav` files inside it, in subfolders
/// too, in name order; other files in it are passed over. A file named directly is tried
/// whatever its extension.
pub fn import_paths(
    state: &mut DawState,
    paths: impl IntoIterator<Item = PathBuf>,
) -> ImportReport {
    let mut report = ImportReport::default();
    for path in paths {
        let files = if path.is_dir() {
            wav_files_in(&path)
        } else {
            vec![path]
        };
        for file in files {
            if AssetBrowser::is_listed(state, &file) {
                report.already_listed += 1;
            } else if AssetBrowser::import(state, &file).is_ok() {
                report.added += 1;
            } else {
                let name = file.file_name().unwrap_or(file.as_os_str());
                report.refused.push(name.to_string_lossy().into_owned());
            }
        }
    }
    report
}

/// The `.wav` files in a folder and its subfolders, sorted by path.
fn wav_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Asset browser panel for importing and selecting audio files
pub struct AssetBrowser;

impl AssetBrowser {
    pub fn show(state: &mut DawState, engine: &mut runtime::AudioEngineHandle, ui: &mut egui::Ui) {
        egui::Panel::left("side_panel").show(ui, |ui| {
            ui.heading("Assets");

            // Import File button (WAV is the only format the engine can decode)
            if ui.button("Import File").clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("WAV audio", &["wav", "WAV"])
                    .pick_files()
            {
                let report = import_paths(state, paths);
                state.status_message = Some(report.message());
            }
            if crate::platform::file_drops_unavailable() {
                ui.small(format!(
                    "Dropping files needs {}=1 under Wayland",
                    crate::platform::X11_ENV
                ))
                .on_hover_text(
                    "The windowing library cannot receive drag and drop on Wayland; \
                     with this set the editor runs through XWayland.",
                );
            } else {
                ui.small("…or drop WAV files or folders onto the window");
            }

            ui.separator();

            // Asset list with drag and drop
            egui::ScrollArea::vertical().show(ui, |ui| {
                for asset_id in &state.imported_assets.clone() {
                    let file_name = asset_id.split(['/', '\\']).next_back().unwrap_or("");
                    let label_text = file_name.trim_end_matches(".wav");

                    let item_id = ui.scope_id().with(asset_id);
                    let response = ui
                        .horizontal(|ui| {
                            Self::audition_button(ui, engine, asset_id);
                            ui.dnd_drag_source(item_id, Arc::new(asset_id.clone()), |ui| {
                                Self::draw_asset_item(ui, asset_id, label_text, state)
                            })
                            .response
                        })
                        .inner;

                    if response.clicked() {
                        SelectionHandler::handle_asset_click(state, asset_id);
                    }
                }
            });
        });
    }

    /// Import files dropped onto the window from the file manager, and while files are
    /// being dragged over it, say what dropping them will do.
    pub fn accept_dropped_files(state: &mut DawState, ctx: &egui::Context) {
        let (hovering, dropped) = ctx.input(|i| {
            let paths = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect::<Vec<_>>();
            (!i.raw.hovered_files.is_empty(), paths)
        });
        if !dropped.is_empty() {
            let report = import_paths(state, dropped);
            state.status_message = Some(report.message());
        }
        if hovering {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("file_drop_overlay"),
            ));
            let screen = ctx.viewport_rect();
            painter.rect_filled(screen, 0.0, egui::Color32::from_black_alpha(140));
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "Drop to add WAV files to Assets",
                egui::FontId::proportional(24.0),
                egui::Color32::WHITE,
            );
        }
    }

    /// Add a file to the asset list if the engine can play it. Returns a user-facing error otherwise.
    pub fn import(state: &mut DawState, path: &std::path::Path) -> Result<(), String> {
        runtime::assets::probe_wav(path).map_err(|e| format!("Cannot import: {e}"))?;
        let asset_id = path.display().to_string();
        if !state.imported_assets.contains(&asset_id) {
            state.imported_assets.push(asset_id);
        }
        Ok(())
    }

    /// A play button to hear the file (from its start, over whatever plays); a stop button
    /// while it plays.
    fn audition_button(ui: &mut egui::Ui, engine: &mut runtime::AudioEngineHandle, asset_id: &str) {
        let playing = engine.previewing() == Some(asset_id);
        let (icon, name) = if playing {
            (Icon::Stop, "Stop listening")
        } else {
            (Icon::Play, "Listen")
        };
        let button = ui
            .add_sized([24.0, 40.0], icon.button(ui, name))
            .on_hover_text(name);
        if button.clicked() {
            if playing {
                engine.stop_preview();
            } else {
                engine.preview(asset_id);
            }
        }
    }

    /// Whether `path` is already in the asset list.
    fn is_listed(state: &DawState, path: &Path) -> bool {
        state.imported_assets.contains(&path.display().to_string())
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

    #[test]
    fn the_import_report_names_a_few_refused_files() {
        let report = ImportReport {
            added: 0,
            already_listed: 0,
            refused: ["a.txt", "b.mp3", "c.ogg", "d.flac"]
                .map(String::from)
                .to_vec(),
        };
        assert_eq!(
            report.message(),
            "4 not WAV audio this can play: a.txt, b.mp3, c.ogg, …"
        );
        assert_eq!(ImportReport::default().message(), "No WAV files to import");
    }
}
