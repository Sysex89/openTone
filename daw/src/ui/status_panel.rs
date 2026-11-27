use crate::project_util::{
    ProjectLoad, build_bank_project, build_project_from_state, build_session_from_project,
};
use crate::state::{DawState, PendingProjectLoad};
use crate::ui::icons::Icon;
use crate::ui::unsaved_prompt::{self, GuardedAction, project_name};
use crate::utils::time_format::format_time;
use anyhow::Result;
use eframe::egui;
use file_format::export::build::{ExportOptions, build_export};
use file_format::export::bundle::bundle_assets;
use file_format::export::serialize::serialize_runtime;
use file_format::project::{load::load_project_from_reader, save::save_project_to_writer};
use runtime::EngineMessage;
use std::fs;
use std::path::PathBuf;

/// How long a status message stays, in seconds.
pub const STATUS_SECONDS: f64 = 8.0;

/// Status panel showing selected item and playhead position
pub struct StatusPanel;

/// Note when the status message appeared, and clear it once it has been up long enough.
fn expire_status(state: &mut DawState, now: f64) {
    match (&state.status_message, &state.status_shown) {
        (Some(message), Some((shown, since))) if message == shown => {
            if now - since >= STATUS_SECONDS {
                state.status_message = None;
                state.status_shown = None;
            }
        }
        (Some(message), _) => state.status_shown = Some((message.clone(), now)),
        (None, _) => state.status_shown = None,
    }
}

impl StatusPanel {
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut runtime::AudioEngineHandle,
        parent: &mut egui::Ui,
    ) {
        let ctx = &parent.ctx().clone();
        expire_status(state, ctx.input(|i| i.time));
        egui::Panel::bottom("status_panel").show(parent, |ui| {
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
                let modified = unsaved_prompt::is_modified(state, engine_handle);
                ui.label(project_name(state))
                    .on_hover_text("The project file");
                if modified {
                    ui.colored_label(egui::Color32::from_rgb(160, 0, 0), "Modified")
                        .on_hover_text("There are changes since the project was last saved");
                }
                if ui.button("New Project").clicked() {
                    unsaved_prompt::request(state, engine_handle, ctx, GuardedAction::NewProject);
                }
                if ui
                    .button("Save")
                    .on_hover_text("Save the project to its file (Ctrl+S)")
                    .clicked()
                {
                    save_project(state, engine_handle, false);
                }
                if ui
                    .button("Save As")
                    .on_hover_text("Save the project to a new file (Ctrl+Shift+S)")
                    .clicked()
                {
                    save_project(state, engine_handle, true);
                }
                if ui.button("Load Project").clicked() {
                    unsaved_prompt::request(state, engine_handle, ctx, GuardedAction::LoadProject);
                }
                ui.menu_button("Recent", |ui| recent_menu(state, engine_handle, ctx, ui))
                    .response
                    .on_hover_text("Projects opened or saved lately");
                if ui.button("Export Runtime").clicked() {
                    match attempt_export(state) {
                        Ok(Some(msg)) => state.status_message = Some(msg),
                        Ok(None) => {}
                        Err(e) => state.status_message = Some(format!("Export failed: {e}")),
                    }
                }
                ui.separator();
                let (can_undo, can_redo) = state
                    .session
                    .as_ref()
                    .map_or((false, false), |s| (s.can_undo, s.can_redo));
                if ui
                    .add_enabled(can_undo, egui::Button::new("Undo"))
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    crate::handlers::commands::step_history(state, engine_handle, true);
                }
                if ui
                    .add_enabled(can_redo, egui::Button::new("Redo"))
                    .on_hover_text("Ctrl+Shift+Z or Ctrl+Y")
                    .clicked()
                {
                    crate::handlers::commands::step_history(state, engine_handle, false);
                }
                if ui.button("?").on_hover_text("Shortcuts (?)").clicked() {
                    state.shortcuts_open = true;
                }
                ui.separator();
                ui.checkbox(&mut state.snap_enabled, "Snap");
                if state.snap_enabled {
                    use crate::state::SnapTo;
                    let has_tempo = state.current_cue().is_some_and(|c| !c.tempo.is_empty());
                    let name = |to: SnapTo| match to {
                        SnapTo::Grid => "grid",
                        SnapTo::Beat => "beats",
                        SnapTo::Bar => "bars",
                    };
                    egui::ComboBox::from_id_salt("snap_to")
                        .selected_text(name(state.snap_to))
                        .show_ui(ui, |ui| {
                            for to in [SnapTo::Grid, SnapTo::Beat, SnapTo::Bar] {
                                ui.selectable_value(&mut state.snap_to, to, name(to));
                            }
                        })
                        .response
                        .on_hover_text(if has_tempo {
                            "Snap to a grid in milliseconds, or to the cue's beats or bars"
                        } else {
                            "Beats and bars need a tempo marker in the cue (right-click the ruler)"
                        });
                }
                if state.snap_enabled && state.snap_to == crate::state::SnapTo::Grid {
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
                let missing = state
                    .session
                    .as_ref()
                    .map(|s| s.missing_files.clone())
                    .unwrap_or_default();
                if let Some(first) = missing.first() {
                    ui.separator();
                    let warning = egui::Color32::from_rgb(160, 0, 0);
                    ui.add(Icon::Warning.image(warning));
                    ui.colored_label(warning, format!("{} file(s) missing", missing.len()))
                        .on_hover_text(missing.join("\n"));
                    if ui
                        .button("Locate…")
                        .on_hover_text(format!("Find {first}; others in the same folder follow"))
                        .clicked()
                    {
                        crate::handlers::commands::locate_missing(state, engine_handle, first);
                    }
                }
                // The voices playing besides the music, each with a stop button.
                let voices: Vec<(runtime::VoiceId, (u64, u64))> = engine_handle
                    .voices()
                    .iter()
                    .map(|(&voice, &key)| (voice, key))
                    .collect();
                if !voices.is_empty() {
                    ui.separator();
                    ui.label("Also playing:");
                }
                for (voice, (bank_id, cue_id)) in voices {
                    let name = state
                        .banks
                        .iter()
                        .find(|b| b.id == bank_id)
                        .and_then(|b| b.cue_infos.iter().find(|c| c.id == cue_id))
                        .map_or("a cue".to_string(), |c| c.name.clone());
                    ui.label(&name);
                    if ui
                        .add(Icon::Close.button(ui, &format!("Stop {name}")).small())
                        .on_hover_text(format!("Stop {name}"))
                        .clicked()
                    {
                        engine_handle.stop_voice(voice);
                    }
                }
                if let Some((bank_id, cue_id)) = engine_handle.pending_cue() {
                    let name = state
                        .banks
                        .iter()
                        .find(|b| b.id == bank_id)
                        .and_then(|b| b.cue_infos.iter().find(|c| c.id == cue_id))
                        .map_or("another cue", |c| c.name.as_str());
                    ui.separator();
                    ui.label(format!("Changing to {name} at the exit point…"));
                }
                ui.separator();
                if state.live.is_some() {
                    ui.label("Watching a game");
                } else if ui
                    .button("Connect to Game…")
                    .on_hover_text("Watch what a running game plays, over its live link")
                    .clicked()
                {
                    state.connect_open = true;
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

/// Replace the session with an empty one. Unsaved edits are lost: go through
/// [`unsaved_prompt::request`] to ask first.
pub fn new_project(state: &mut DawState, engine_handle: &mut runtime::AudioEngineHandle) {
    state.imported_assets.clear();
    state.saved_assets.clear();
    state.removed_assets.clear();
    state.saved_parameter_values.clear();
    state.reset_for_new_session();
    engine_handle.send(EngineMessage::NewProject {
        name: "Untitled".to_string(),
        sample_rate: None,
    });
    state.status_message = None;
}

/// Ask for a project file and start loading it in place of the session. Unsaved edits are
/// lost: go through [`unsaved_prompt::request`] to ask first.
pub fn pick_and_load_project(state: &mut DawState, engine_handle: &mut runtime::AudioEngineHandle) {
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("Regxis Project", &["rgxproj"])
        .pick_file()
        && let Err(e) = start_project_load(state, engine_handle, path, false)
    {
        state.status_message = Some(format!("Load failed: {e}"));
    }
}

/// Build the runtime export and write it where the user chooses, with its audio in a
/// directory beside it and a diagnostics JSON.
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
    let mut artifact = build_export(
        &project,
        &ExportOptions {
            target_sample_rate: state.sample_rate,
            ..ExportOptions::default()
        },
    )?;
    // Copy the audio next to the export so the two can be moved or shipped together.
    artifact
        .diagnostics
        .extend(bundle_assets(&mut artifact.session, &path));
    let bytes = serialize_runtime(&artifact.session)?;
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

/// Save the project and report the outcome in the status bar. Writes to the file the
/// project was last saved to or loaded from; asks for one if there is none or `save_as`.
pub fn save_project(
    state: &mut DawState,
    engine_handle: &mut runtime::AudioEngineHandle,
    save_as: bool,
) {
    state.status_message = match save_project_logic(state, engine_handle, save_as) {
        Ok(Some(path)) => {
            state.saved_assets = state.imported_assets.clone();
            state.saved_parameter_values = engine_handle.parameters_set();
            remember_project(state, &path);
            Some(format!("Saved {}", path.display()))
        }
        Ok(None) => return,
        Err(e) => Some(format!("Save failed: {e}")),
    };
}

fn save_project_logic(
    state: &DawState,
    engine_handle: &mut runtime::AudioEngineHandle,
    save_as: bool,
) -> Result<Option<PathBuf>> {
    let Some(project) = build_project_from_state(state) else {
        return Ok(None);
    };
    let known_path = state.session.as_ref().and_then(|s| s.project_path.clone());
    let path = match known_path {
        Some(path) if !save_as => path,
        known_path => {
            let mut dialog = rfd::FileDialog::new().add_filter("Regxis Project", &["rgxproj"]);
            dialog = match &known_path {
                Some(path) => {
                    if let Some(dir) = path.parent() {
                        dialog = dialog.set_directory(dir);
                    }
                    dialog.set_file_name(
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                }
                None => dialog.set_file_name("untitled.rgxproj"),
            };
            let Some(path) = dialog.save_file() else {
                return Ok(None);
            };
            path
        }
    };
    write_project(&path, &project)?;
    engine_handle.send(EngineMessage::SaveProject { path: path.clone() });
    Ok(Some(path))
}

/// Write a project (or bank) file. The file is written beside its destination and renamed
/// over it, so a failed save never leaves a half-written project behind.
pub fn write_project(
    path: &std::path::Path,
    project: &file_format::project::model::Project,
) -> Result<()> {
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(".saving");
    let temp = path.with_file_name(temp_name);
    let result = fs::File::create(&temp)
        .map_err(anyhow::Error::from)
        .and_then(|file| {
            let mut writer = std::io::BufWriter::new(file);
            save_project_to_writer(&mut writer, project)?;
            std::io::Write::flush(&mut writer)?;
            Ok(())
        })
        .and_then(|()| Ok(fs::rename(&temp, path)?));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Ask where to and write bank `bank_id` as a bank file (`.rgxbank`).
pub fn export_bank(state: &mut DawState, bank_id: runtime::BankId) {
    let Some(project) = build_bank_project(state, bank_id) else {
        return;
    };
    let name = &project.session.banks[0].name;
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Regxis Bank", &["rgxbank"])
        .set_file_name(format!("{name}.rgxbank"))
        .save_file()
    else {
        return;
    };
    state.status_message = Some(match write_project(&path, &project) {
        Ok(()) => format!("Exported bank to {}", path.display()),
        Err(e) => format!("Bank export failed: {e}"),
    });
}

/// Ask for a bank file and add its bank(s) to the session. A project file works too: all
/// of its banks are added.
pub fn import_bank(state: &mut DawState, engine_handle: &runtime::AudioEngineHandle) {
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("Regxis Bank or Project", &["rgxbank", "rgxproj"])
        .pick_file()
        && let Err(e) = start_project_load(state, engine_handle, path, true)
    {
        state.status_message = Some(format!("Import failed: {e}"));
    }
}

/// Parse a project or bank file (with migrations) and start building its runtime session on
/// a background thread; [`finish_project_load`] hands it to the engine when it is ready:
/// as the new session, or with `import_banks` as extra banks of the current one.
pub fn start_project_load(
    state: &mut DawState,
    engine_handle: &runtime::AudioEngineHandle,
    path: PathBuf,
    import_banks: bool,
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
    state.pending_project = Some(PendingProjectLoad {
        path,
        result: rx,
        import_banks,
    });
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
    for w in &loaded.warnings {
        eprintln!("Load warning: {w}");
    }
    let problems = match loaded.warnings.len() {
        0 => String::new(),
        n => format!(" with {n} problem(s), e.g. {}", loaded.warnings[0]),
    };
    if pending.import_banks {
        state.pending_project = None;
        for asset in &project.assets {
            if !state.imported_assets.contains(&asset.path) {
                state.imported_assets.push(asset.path.clone());
            }
        }
        // Bring the definitions and labels of the parameters the bank reads, unless already
        // defined in this session.
        for (name, definition) in loaded.session.parameters {
            if !engine_handle.session().parameters.contains_key(&name) {
                engine_handle.send(EngineMessage::DefineParameter {
                    name,
                    definition: Some(definition),
                });
            }
        }
        for (name, labels) in loaded.session.parameter_labels {
            if !engine_handle.session().parameter_labels.contains_key(&name) {
                engine_handle.send(EngineMessage::SetParameterLabels { name, labels });
            }
        }
        let mut banks: Vec<runtime::Bank> = loaded.session.banks.into_values().collect();
        banks.sort_by_key(|b| b.id);
        let count = banks.len();
        for bank in banks {
            engine_handle.send(EngineMessage::AddBank(Box::new(bank)));
        }
        state.status_message = Some(format!(
            "Imported {count} bank(s) from {}{problems}",
            path.display()
        ));
        return;
    }
    state.reset_for_new_session();
    state.imported_assets = project.assets.iter().map(|a| a.path.clone()).collect();
    state.saved_assets = state.imported_assets.clone();
    state.removed_assets.clear();
    if let Some(ui) = &project.ui_state {
        if let Some(zoom) = ui.zoom {
            state.viewport.zoom = zoom.clamp(state.config.min_zoom, state.config.max_zoom);
        }
        if let Some(snap) = ui.snap_enabled {
            state.snap_enabled = snap;
        }
        if let Some(interval) = ui.snap_interval_samples {
            // A project with no rate is taken to be at the engine's.
            let project_rate = match project.session.sample_rate {
                0 => state.sample_rate,
                rate => rate,
            };
            let rescaled =
                interval as u128 * state.sample_rate as u128 / project_rate.max(1) as u128;
            state.snap_interval_samples = u64::try_from(rescaled).unwrap_or(u64::MAX).max(1);
        }
    }
    state.viewport.view_offset_samples = 0;
    engine_handle.replace_session(loaded.session, loaded.active_cue);
    for (name, value) in project
        .ui_state
        .iter()
        .flat_map(|ui| ui.parameter_values.iter())
    {
        engine_handle.set_parameter(name, *value);
    }
    // As the engine holds them (kept in range), so loading alone changes nothing.
    state.saved_parameter_values = engine_handle.parameters_set();

    state.status_message = Some(format!("Loaded {}{problems}", path.display()));
    remember_project(state, &path);
}

/// Put a project just loaded or saved at the top of the recent projects.
fn remember_project(state: &mut DawState, path: &std::path::Path) {
    if let Some(recent) = &mut state.recent
        && let Err(e) = recent.add(path)
    {
        state.status_message = Some(format!("Could not update the recent projects: {e}"));
    }
}

/// The recent projects (opening one asks to save changes first), clearing the ones whose
/// files are gone, and whether to reopen the last at startup.
fn recent_menu(
    state: &mut DawState,
    engine: &mut runtime::AudioEngineHandle,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
) {
    let Some(recent) = &state.recent else {
        ui.label("No place to keep a list (no configuration folder)");
        return;
    };
    let projects = recent.projects().to_vec();
    let mut reopen = recent.reopen_last();
    if projects.is_empty() {
        ui.label("No recent projects");
    }
    let mut open = None;
    let mut missing = 0;
    for path in &projects {
        let exists = path.is_file();
        missing += usize::from(!exists);
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let button = ui
            .add_enabled(exists, egui::Button::new(name))
            .on_hover_text(path.display().to_string())
            .on_disabled_hover_text(format!("Not found: {}", path.display()));
        if button.clicked() {
            open = Some(path.clone());
            ui.close();
        }
    }
    ui.separator();
    let mut result = Ok(());
    if missing > 0
        && ui.button(format!("Remove {missing} missing")).clicked()
        && let Some(recent) = &mut state.recent
    {
        result = recent.remove_missing().map(drop);
    }
    if ui
        .checkbox(&mut reopen, "Reopen last project at startup")
        .changed()
        && let Some(recent) = &mut state.recent
    {
        result = recent.set_reopen_last(reopen);
    }
    if let Err(e) = result {
        state.status_message = Some(format!("Could not update the recent projects: {e}"));
    }
    if let Some(path) = open {
        unsaved_prompt::request(state, engine, ctx, GuardedAction::LoadPath(path));
    }
}

/// At startup: load the last project, if the recent projects say to and its file is there.
pub fn reopen_last_project(state: &mut DawState, engine: &runtime::AudioEngineHandle) {
    let Some(path) = state
        .recent
        .as_ref()
        .and_then(|r| r.startup_project())
        .map(std::path::Path::to_path_buf)
    else {
        return;
    };
    if !path.is_file() {
        state.status_message = Some(format!(
            "The last project, {}, was not found",
            path.display()
        ));
    } else if let Err(e) = start_project_load(state, engine, path, false) {
        state.status_message = Some(format!("Load failed: {e}"));
    }
}
