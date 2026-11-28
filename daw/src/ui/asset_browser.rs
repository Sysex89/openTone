use crate::handlers::selection::SelectionHandler;
use crate::state::DawState;
use crate::ui::colors::color_from_string;
use crate::ui::icons::Icon;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What importing a batch of files did, for the status bar.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub already_listed: usize,
    /// Names of files that are not audio the engine can play.
    pub refused: Vec<String>,
    /// The audio files now in Assets (added or already there), in the order given.
    pub files: Vec<String>,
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
                report.files.push(file.display().to_string());
            } else if AssetBrowser::import(state, &file).is_ok() {
                report.added += 1;
                report.files.push(file.display().to_string());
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

/// How the session uses an audio file: the clips that play it and the cues they are in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AssetUsage {
    pub clips: usize,
    pub cues: usize,
}

/// How every bank and cue of `session` uses each audio file, by path. Files no clip uses
/// are left out.
pub fn asset_usage(session: &runtime::Session) -> HashMap<&str, AssetUsage> {
    let mut usage: HashMap<&str, AssetUsage> = HashMap::new();
    for bank in session.banks.values() {
        for cue in bank.cues.values() {
            let mut in_cue = HashSet::new();
            let clips = cue
                .layers
                .iter()
                .flat_map(|l| l.elements.iter())
                .flat_map(|e| e.clips.iter());
            for clip in clips {
                let entry = usage.entry(clip.asset_id.as_str()).or_default();
                entry.clips += 1;
                if in_cue.insert(clip.asset_id.as_str()) {
                    entry.cues += 1;
                }
            }
        }
    }
    usage
}

/// Take `paths` out of the asset list, and out of the selection and the audition.
pub fn remove_assets(
    state: &mut DawState,
    engine: &mut runtime::AudioEngineHandle,
    paths: &[String],
) {
    state.imported_assets.retain(|a| !paths.contains(a));
    for path in paths {
        if !state.removed_assets.contains(path) {
            state.removed_assets.push(path.clone());
        }
    }
    if state
        .selection
        .selected_asset_id
        .as_ref()
        .is_some_and(|a| paths.contains(a))
    {
        state.selection.selected_asset_id = None;
    }
    if engine
        .previewing()
        .is_some_and(|p| paths.iter().any(|a| a == p))
    {
        engine.stop_preview();
    }
    state.status_message = Some(match paths {
        [one] => format!("Removed {} from Assets", file_name(one)),
        many => format!("Removed {} unused file(s) from Assets", many.len()),
    });
}

/// List again the files removed from the asset list that a clip plays once more (as after
/// undoing the deletion of a file's last clip, then removing the file). Returns whether any
/// was.
pub fn relist_used_assets(state: &mut DawState, session: &runtime::Session) -> bool {
    let usage = asset_usage(session);
    let (back, still_removed): (Vec<String>, Vec<String>) =
        std::mem::take(&mut state.removed_assets)
            .into_iter()
            .partition(|path| usage.contains_key(path.as_str()));
    state.removed_assets = still_removed;
    let relisted = !back.is_empty();
    // One listed again (imported anew, say) stays listed once.
    for path in back {
        if !state.imported_assets.contains(&path) {
            state.imported_assets.push(path);
        }
    }
    relisted
}

/// The file name of a path, either separator.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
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

            let usage: HashMap<String, AssetUsage> = asset_usage(engine.session())
                .into_iter()
                .map(|(path, usage)| (path.to_string(), usage))
                .collect();
            let unused: Vec<String> = state
                .imported_assets
                .iter()
                .filter(|a| !usage.contains_key(a.as_str()))
                .cloned()
                .collect();
            let mut remove: Option<Vec<String>> = None;
            if ui
                .add_enabled(!unused.is_empty(), egui::Button::new("Remove unused"))
                .on_hover_text("Take the files no clip uses out of Assets")
                .on_disabled_hover_text("Every file in Assets is used by a clip")
                .clicked()
            {
                remove = Some(unused);
            }

            ui.separator();

            // Asset list with drag and drop
            egui::ScrollArea::vertical().show(ui, |ui| {
                for asset_id in &state.imported_assets.clone() {
                    let label_text = file_name(asset_id).trim_end_matches(".wav");
                    let used = usage.get(asset_id).copied();

                    let item_id = ui.scope_id().with(asset_id);
                    let response = ui
                        .horizontal(|ui| {
                            Self::audition_button(ui, engine, asset_id);
                            // Right to left: the remove button, then the item in the rest.
                            let row = egui::vec2(ui.available_width(), ASSET_ROW_HEIGHT);
                            let layout = egui::Layout::right_to_left(egui::Align::Center);
                            ui.allocate_ui_with_layout(row, layout, |ui| {
                                if Self::remove_button(ui, used).clicked() {
                                    remove = Some(vec![asset_id.clone()]);
                                }
                                ui.dnd_drag_source(item_id, Arc::new(asset_id.clone()), |ui| {
                                    Self::draw_asset_item(ui, asset_id, label_text, used, state)
                                })
                                .response
                            })
                            .inner
                        })
                        .inner;

                    if response.clicked() {
                        SelectionHandler::handle_asset_click(state, asset_id);
                    }
                    response.context_menu(|ui| {
                        if ui
                            .add_enabled(used.is_none(), egui::Button::new("Remove from Assets"))
                            .on_disabled_hover_text(in_use_text(used))
                            .clicked()
                        {
                            remove = Some(vec![asset_id.clone()]);
                            ui.close();
                        }
                    });
                }
            });
            if let Some(paths) = remove {
                remove_assets(state, engine, &paths);
            }
        });
    }

    /// The button taking an asset out of the list; only for files no clip uses.
    fn remove_button(ui: &mut egui::Ui, used: Option<AssetUsage>) -> egui::Response {
        ui.add_enabled(
            used.is_none(),
            Icon::Close.button(ui, "Remove from Assets").small(),
        )
        .on_hover_text("Remove from Assets")
        .on_disabled_hover_text(in_use_text(used))
    }

    /// Import files dropped onto the window from the file manager, placing them on the track
    /// they were dropped on, if any; and while files are being dragged over the window, say
    /// what dropping them will do.
    pub fn accept_dropped_files(
        state: &mut DawState,
        engine: &mut runtime::AudioEngineHandle,
        ctx: &egui::Context,
    ) {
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
            // The system's pointer; without a native window (tests), egui's.
            let pointer = crate::platform::pointer_in_window(ctx).or_else(|| {
                ctx.input(|i| i.viewport().inner_rect)
                    .is_none()
                    .then(|| ctx.input(|i| i.pointer.latest_pos()))
                    .flatten()
            });
            let report = import_paths(state, dropped);
            let mut message = report.message();
            if let Some(pos) = pointer
                && let Some(placed) = crate::handlers::drag_drop::place_dropped_files(
                    state,
                    engine,
                    pos.into(),
                    &report.files,
                )
            {
                message = format!("{message}; {placed}");
            }
            state.status_message = Some(message);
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
                "Drop on a track to place the files there, anywhere else to add them to Assets",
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

    /// An asset's tile: its colour and name, dimmed and marked if no clip uses it.
    fn draw_asset_item(
        ui: &mut egui::Ui,
        asset_id: &str,
        label_text: &str,
        used: Option<AssetUsage>,
        state: &DawState,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ASSET_ROW_HEIGHT),
            egui::Sense::click(),
        );
        let response = response.on_hover_text(match used {
            Some(usage) => in_use_text(Some(usage)),
            None => "No clip uses this file".to_string(),
        });

        let is_selected = state.selection.selected_asset_id.as_deref() == Some(asset_id);
        let color = color_from_string(asset_id);
        let color = if used.is_some() {
            color
        } else {
            color.gamma_multiply(0.35)
        };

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
        if used.is_none() {
            ui.painter().text(
                rect.right_bottom() + egui::vec2(-6.0, -4.0),
                egui::Align2::RIGHT_BOTTOM,
                "unused",
                egui::FontId::proportional(10.0),
                egui::Color32::from_gray(200),
            );
        }

        response
    }
}
/// Height of a row of the asset list.
const ASSET_ROW_HEIGHT: f32 = 40.0;

/// What a file is used by, for hover text.
fn in_use_text(used: Option<AssetUsage>) -> String {
    match used {
        Some(AssetUsage { clips, cues }) => {
            format!("Used by {clips} clip(s) in {cues} cue(s): delete those first to remove it")
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_asset_relisted_while_listed_is_listed_once() {
        let mut state = DawState::new(48_000);
        let mut session = runtime::Session::new("s".into());
        let mut bank = runtime::Bank::new(0, "b".into(), runtime::LoadPriority::Essential);
        let mut cue = runtime::Cue::new(0, "c".into(), 48_000);
        let mut layer = runtime::Layer::new(0, "l".into());
        let mut element =
            runtime::Element::new(0, 0, runtime::ElementType::Sequential, "e".into(), 0, 10);
        element.add_clip(runtime::Clip::missing("/a.wav", "a.wav", 0, 10));
        layer.add_element(element);
        cue.add_layer(layer);
        bank.add_cue(cue);
        session.add_bank(bank);
        // Removed, imported again, then the removal undone: back in use, and listed.
        state.removed_assets = vec!["/a.wav".into()];
        state.imported_assets = vec!["/a.wav".into()];
        assert!(relist_used_assets(&mut state, &session));
        assert_eq!(state.imported_assets, ["/a.wav"]);
    }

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
            files: Vec::new(),
        };
        assert_eq!(
            report.message(),
            "4 not WAV audio this can play: a.txt, b.mp3, c.ogg, …"
        );
        assert_eq!(ImportReport::default().message(), "No WAV files to import");
    }
}
