use crate::project_util::{ProjectLoad, build_project_from_state, build_session_from_project};
use crate::state::{DawState, PendingProjectLoad};
use crate::utils::time_format::format_time;
use anyhow::Result;
use eframe::egui;
use file_format::export::build::{ExportOptions, build_export};
use file_format::project::{load::load_project_from_reader, save::save_project_to_writer};
use runtime::EngineMessage;
use std::fs;
use std::path::PathBuf;

/// Status panel showing selected item and playhead position
pub struct StatusPanel;

impl StatusPanel {
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut runtime::AudioEngineHandle,
        ctx: &egui::Context,
    ) {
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
                ui.separator();
                if ui.button("New Project").clicked() {
                    state.imported_assets.clear();
                    state.reset_for_new_session();
                    engine_handle.send(EngineMessage::NewProject {
                        name: "Untitled".to_string(),
                        sample_rate: None,
                    });
                    state.status_message = None;
                }
                if ui.button("Save Project").clicked() {
                    match save_project_logic(state, engine_handle) {
                        Ok(Some(path)) => {
                            state.status_message = Some(format!("Saved {}", path.display()))
                        }
                        Ok(None) => {}
                        Err(e) => state.status_message = Some(format!("Save failed: {e}")),
                    }
                }
                if ui.button("Load Project").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Regxis Project", &["rgxproj"])
                        .pick_file()
                    && let Err(e) = start_project_load(state, engine_handle, path)
                {
                    state.status_message = Some(format!("Load failed: {e}"));
                }
                if ui.button("Export Runtime").clicked() {
                    match attempt_export(state) {
                        Ok(Some(msg)) => state.status_message = Some(msg),
                        Ok(None) => {}
                        Err(e) => state.status_message = Some(format!("Export failed: {e}")),
                    }
                }
                ui.separator();
                ui.checkbox(&mut state.snap_enabled, "Snap");
                if state.snap_enabled {
                    // Display interval in ms and allow editing
                    let mut interval_ms: f32 =
                        (state.snap_interval_samples as f32 / state.sample_rate as f32) * 1000.0;
                    let slider = egui::Slider::new(&mut interval_ms, 5.0..=1000.0)
                        .logarithmic(true)
                        .text("ms");
                    if ui.add(slider).changed() {
                        interval_ms = interval_ms.max(1.0);
                        state.snap_interval_samples =
                            ((interval_ms / 1000.0) * state.sample_rate as f32) as u64;
                        state.snap_interval_samples = state.snap_interval_samples.max(1);
                    }
                }
                if let Some(reason) = &state.audio_output_error {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::from_rgb(160, 0, 0),
                        "No audio output: playback is silent",
                    )
                    .on_hover_text(reason);
                }
                let loading = engine_handle.loads_in_progress();
                if loading > 0 {
                    ui.separator();
                    ui.label(format!("Loading {loading} audio file(s)..."));
                }
                if let Some(msg) = &state.status_message {
                    ui.separator();
                    ui.label(msg);
                }
            });
        });
    }
}

/// Build the runtime export and write it (plus a diagnostics JSON next to it) where the user chooses.
fn attempt_export(state: &DawState) -> Result<Option<String>> {
    let Some(project) = build_project_from_state(state) else {
        return Ok(None);
    };
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Regxis Runtime Export", &["otex"])
        .set_file_name("session.otex")
        .save_file()
    else {
        return Ok(None);
    };
    let artifact = build_export(
        &project,
        &ExportOptions {
            target_sample_rate: state.sample_rate,
            ..ExportOptions::default()
        },
    )?;
    let bytes = file_format::export::serialize::serialize_runtime(
        &artifact.session,
        file_format::export::serialize::RuntimeEncoding::Bincode,
    )?;
    fs::write(&path, bytes)?;
    let diag_path = path.with_extension("diagnostics.json");
    fs::write(
        &diag_path,
        serde_json::to_string_pretty(&artifact.diagnostics)?,
    )?;
    let warnings = artifact
        .diagnostics
        .iter()
        .filter(|d| !matches!(d.level, file_format::ExportDiagnosticLevel::Info))
        .count();
    Ok(Some(format!(
        "Exported {} ({warnings} warning(s), see {})",
        path.display(),
        diag_path.display()
    )))
}

fn save_project_logic(
    state: &DawState,
    engine_handle: &mut runtime::AudioEngineHandle,
) -> Result<Option<PathBuf>> {
    let Some(project) = build_project_from_state(state) else {
        return Ok(None);
    };
    let default_name = state
        .session
        .as_ref()
        .and_then(|s| s.project_path.as_ref())
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled.rgxproj".to_string());
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Regxis Project", &["rgxproj"])
        .set_file_name(default_name)
        .save_file()
    else {
        return Ok(None);
    };
    let file = fs::File::create(&path)?;
    save_project_to_writer(std::io::BufWriter::new(file), &project)?;
    engine_handle.send(EngineMessage::SaveProject { path: path.clone() });
    Ok(Some(path))
}

/// Parse a project file (with migrations) and start building its runtime session on a
/// background thread; [`finish_project_load`] hands it to the engine when it is ready.
fn start_project_load(
    state: &mut DawState,
    engine_handle: &runtime::AudioEngineHandle,
    path: PathBuf,
) -> Result<()> {
    let file = fs::File::open(&path)?;
    let project = load_project_from_reader(std::io::BufReader::new(file))?;
    let loader = engine_handle.loader();
    let (tx, rx) = std::sync::mpsc::channel();
    let thread_path = path.clone();
    std::thread::Builder::new()
        .name("project-loader".into())
        .spawn(move || {
            let loaded = build_session_from_project(
                &project,
                loader.sample_rate(),
                Some(thread_path),
                |asset, offset| loader.clip(asset, offset),
            );
            let _ = tx.send(ProjectLoad { project, loaded });
        })?;
    state.status_message = Some(format!("Loading {}...", path.display()));
    state.pending_project = Some(PendingProjectLoad { path, result: rx });
    Ok(())
}

/// If a project started by "Load Project" has finished loading, switch to it and restore the
/// editor state saved alongside it.
pub fn finish_project_load(state: &mut DawState, engine_handle: &mut runtime::AudioEngineHandle) {
    let Some(pending) = &state.pending_project else {
        return;
    };
    let ProjectLoad { project, loaded } = match pending.result.try_recv() {
        Ok(done) => done,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            state.status_message = Some(format!(
                "Load failed: {} could not be read",
                pending.path.display()
            ));
            state.pending_project = None;
            return;
        }
    };
    let path = pending.path.clone();
    state.reset_for_new_session();
    state.imported_assets = project.assets.iter().map(|a| a.path.clone()).collect();
    if let Some(ui) = &project.ui_state {
        if let Some(zoom) = ui.zoom {
            state.viewport.zoom = zoom.clamp(state.config.min_zoom, state.config.max_zoom);
        }
        if let Some(snap) = ui.snap_enabled {
            state.snap_enabled = snap;
        }
        if let Some(interval) = ui.snap_interval_samples {
            let project_rate = project.session.sample_rate.max(1) as u64;
            state.snap_interval_samples =
                (interval * state.sample_rate as u64 / project_rate).max(1);
        }
    }
    state.viewport.view_offset_samples = 0;
    engine_handle.replace_session(loaded.session, loaded.active_cue);

    for w in &loaded.warnings {
        eprintln!("Load warning: {w}");
    }
    state.status_message = Some(match loaded.warnings.len() {
        0 => format!("Loaded {}", path.display()),
        n => format!(
            "Loaded {} with {n} problem(s), e.g. {}",
            path.display(),
            loaded.warnings[0]
        ),
    });
}
