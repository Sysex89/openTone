//! Project files: starting a new project, loading one (on a background thread), saving,
//! and writing a bank to its own file or bringing one in. The files are asked of the host's
//! [`FileDialogs`].

use crate::dialogs::{FileDialogs, FileRequest};
use crate::project_util::{
    ProjectLoad, build_bank_project, build_project_from_state, build_session_from_project,
};
use crate::state::{DawState, PendingProjectLoad};
use anyhow::Result;
use opentone_format::export::build::{ExportOptions, build_export};
use opentone_format::export::bundle::bundle_assets;
use opentone_format::export::serialize::serialize_runtime;
use opentone_format::project::{load::load_project_from_reader, save::save_project_to_writer};
use opentone_runtime::{AudioEngineHandle, EngineMessage};
use std::fs;
use std::path::PathBuf;

/// The question for a project file.
fn project_files() -> FileRequest {
    FileRequest::new("Regxis Project", &["rgxproj"])
}

/// The project's file name, or "Untitled" before its first save.
pub fn project_name(state: &DawState) -> String {
    state
        .session
        .as_ref()
        .and_then(|s| s.project_path.as_ref())
        .and_then(|p| p.file_name())
        .map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned())
}

/// Whether the project has changed since it was last saved, loaded or created: the session
/// (tracked by the engine), the asset list (kept by the editor) or the parameter values set
/// to try out rules.
pub fn is_modified(state: &DawState, engine: &AudioEngineHandle) -> bool {
    engine.is_modified()
        || state.assets_modified()
        || engine.parameters_set() != state.saved_parameter_values
}

/// Mark the editor and engine as clean (unmodified), for an embedded host that saves the
/// project snapshot into its own document instead of a standalone `.rgxproj` file.
pub fn mark_saved(state: &mut DawState, engine: &mut AudioEngineHandle) {
    engine.mark_saved();
    state.saved_assets = state.imported_assets.clone();
    state.saved_parameter_values = engine.parameters_set();
}

/// Build an in-memory [`opentone_format::project::model::Project`] snapshot from `state`. If
/// `asset_root` is given, asset and clip paths inside it are stored as portable relative
/// paths.
pub fn snapshot_project(
    state: &DawState,
    asset_root: Option<&std::path::Path>,
) -> Option<opentone_format::project::model::Project> {
    let mut project = build_project_from_state(state)?;
    if let Some(root) = asset_root {
        crate::project_util::rebase_project_paths_relative(&mut project, root);
    }
    Some(project)
}

/// Load an in-memory [`opentone_format::project::model::Project`] directly into `state` and
/// `engine`, for an embedded host that reads project data itself. If `asset_root` is given,
/// relative asset and clip paths are resolved against it first. Returns any non-fatal load
/// warnings.
pub fn load_project_from_model(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    mut project: opentone_format::project::model::Project,
    asset_root: Option<&std::path::Path>,
    project_path: Option<PathBuf>,
) -> Vec<String> {
    if let Some(root) = asset_root {
        crate::project_util::resolve_project_paths(&mut project, root);
    }
    let loader = engine.loader();
    let loaded = build_session_from_project(
        &project,
        loader.sample_rate(),
        project_path,
        |asset, offset| loader.clip(asset, offset),
    );
    let warnings = loaded.warnings.clone();
    switch_to_loaded(state, engine, ProjectLoad { project, loaded });
    warnings
}

/// Start loading an in-memory [`opentone_format::project::model::Project`] on a background
/// thread; [`finish_project_load`] installs it once audio decoding finishes.
pub fn start_project_load_from_model(
    state: &mut DawState,
    engine_handle: &AudioEngineHandle,
    mut project: opentone_format::project::model::Project,
    asset_root: Option<&std::path::Path>,
    label: impl Into<String>,
) -> Result<()> {
    if let Some(root) = asset_root {
        crate::project_util::resolve_project_paths(&mut project, root);
    }
    let label = label.into();
    let loader = engine_handle.loader();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("project-loader".into())
        .spawn(move || {
            let loaded = build_session_from_project(
                &project,
                loader.sample_rate(),
                None,
                |asset, offset| loader.clip(asset, offset),
            );
            let _ = tx.send(ProjectLoad { project, loaded });
        })?;
    state.status_message = Some(format!("Loading {label}..."));
    state.pending_project = Some(PendingProjectLoad {
        label,
        file: None,
        result: rx,
        import_banks: false,
    });
    Ok(())
}

/// Replace the session with an empty one. Unsaved edits are lost: ask first, as the
/// desktop app's `opentone_ui::ui::unsaved_prompt::request` does.
pub fn new_project(state: &mut DawState, engine_handle: &mut opentone_runtime::AudioEngineHandle) {
    state.imported_assets.clear();
    state.saved_assets.clear();
    state.removed_assets.clear();
    state.relinked_assets.clear();
    state.saved_parameter_values.clear();
    state.reset_for_new_session();
    engine_handle.send(EngineMessage::NewProject {
        name: "Untitled".to_string(),
        sample_rate: None,
    });
    // At once, not when the engine's report comes round: a host may snapshot straight away.
    state.update_session(engine_handle.session_info());
    state.status_message = None;
}

/// Ask for a project file and start loading it in place of the session. Unsaved edits are
/// lost: ask first, as the desktop app's `opentone_ui::ui::unsaved_prompt::request` does.
pub fn pick_and_load_project(
    state: &mut DawState,
    engine_handle: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
) {
    if let Some(path) = dialogs.pick_file(&project_files())
        && let Err(e) = start_project_load(state, engine_handle, path, false)
    {
        state.status_message = Some(format!("Load failed: {e}"));
    }
}

/// Build the runtime export and write it to `path`, with its audio in a directory beside it
/// and a diagnostics JSON. Returns a short summary message, or `None` if no session is loaded.
pub fn export_runtime_to_path(state: &DawState, path: &std::path::Path) -> Result<Option<String>> {
    let Some(project) = build_project_from_state(state) else {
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
        .extend(bundle_assets(&mut artifact.session, path));
    let bytes = serialize_runtime(&artifact.session)?;
    fs::write(path, bytes)?;
    let diag_path = path.with_extension("diagnostics.json");
    fs::write(
        &diag_path,
        serde_json::to_string_pretty(&artifact.diagnostics)?,
    )?;
    let warnings = artifact
        .diagnostics
        .iter()
        .filter(|d| !matches!(d.level, opentone_format::ExportDiagnosticLevel::Info))
        .count();
    Ok(Some(format!(
        "Exported {} ({warnings} warning(s), see {})",
        path.display(),
        diag_path.display()
    )))
}

/// Build the runtime export and write it where the user chooses, with its audio in a
/// directory beside it and a diagnostics JSON.
pub fn attempt_export(state: &DawState, dialogs: &dyn FileDialogs) -> Result<Option<String>> {
    if state.session.is_none() {
        return Ok(None);
    }
    let request = FileRequest::new("Regxis Runtime Export", &["otex"]).file_name("session.otex");
    let Some(path) = dialogs.save_file(&request) else {
        return Ok(None);
    };
    export_runtime_to_path(state, &path)
}

/// Save the project and report the outcome in the status bar. Writes to the file the
/// project was last saved to or loaded from; asks for one if there is none or `save_as`.
pub fn save_project(
    state: &mut DawState,
    engine_handle: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    save_as: bool,
) {
    // Edits sent this frame are not yet in `state.session`, but the save marks them saved.
    state.update_session(engine_handle.session_info());
    state.status_message = match save_project_logic(state, engine_handle, dialogs, save_as) {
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
    engine_handle: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    save_as: bool,
) -> Result<Option<PathBuf>> {
    let Some(project) = build_project_from_state(state) else {
        return Ok(None);
    };
    let known_path = state.session.as_ref().and_then(|s| s.project_path.clone());
    let path = match known_path {
        Some(path) if !save_as => path,
        known_path => {
            let mut request = project_files();
            request = match &known_path {
                Some(path) => {
                    if let Some(dir) = path.parent() {
                        request = request.directory(dir);
                    }
                    request.file_name(
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                }
                None => request.file_name("untitled.rgxproj"),
            };
            let Some(path) = dialogs.save_file(&request) else {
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
    project: &opentone_format::project::model::Project,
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
pub fn export_bank(
    state: &mut DawState,
    bank_id: opentone_runtime::BankId,
    dialogs: &dyn FileDialogs,
) {
    let Some(project) = build_bank_project(state, bank_id) else {
        return;
    };
    let name = &project.session.banks[0].name;
    let request =
        FileRequest::new("Regxis Bank", &["rgxbank"]).file_name(format!("{name}.rgxbank"));
    let Some(path) = dialogs.save_file(&request) else {
        return;
    };
    state.status_message = Some(match write_project(&path, &project) {
        Ok(()) => format!("Exported bank to {}", path.display()),
        Err(e) => format!("Bank export failed: {e}"),
    });
}

/// Ask for a bank file and add its bank(s) to the session. A project file works too: all
/// of its banks are added.
pub fn import_bank(
    state: &mut DawState,
    engine_handle: &opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
) {
    let request = FileRequest::new("Regxis Bank or Project", &["rgxbank", "rgxproj"]);
    if let Some(path) = dialogs.pick_file(&request)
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
    engine_handle: &opentone_runtime::AudioEngineHandle,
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
        label: path.display().to_string(),
        file: Some(path),
        result: rx,
        import_banks,
    });
    Ok(())
}

/// If a project started by "Load Project" has finished loading, switch to it and restore the
/// editor state saved alongside it (or, for a bank import, add its banks).
pub fn finish_project_load(
    state: &mut DawState,
    engine_handle: &mut opentone_runtime::AudioEngineHandle,
) {
    let Some(pending) = &state.pending_project else {
        return;
    };
    let done = match pending.result.try_recv() {
        Ok(done) => done,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            state.status_message =
                Some(format!("Load failed: {} could not be read", pending.label));
            state.pending_project = None;
            return;
        }
    };
    let (label, file, import_banks) = (
        pending.label.clone(),
        pending.file.clone(),
        pending.import_banks,
    );
    state.pending_project = None;
    for w in &done.loaded.warnings {
        eprintln!("Load warning: {w}");
    }
    let problems = match done.loaded.warnings.first() {
        None => String::new(),
        Some(first) => format!(
            " with {} problem(s), e.g. {first}",
            done.loaded.warnings.len()
        ),
    };
    if import_banks {
        let count = import_loaded_banks(state, engine_handle, done);
        state.status_message = Some(format!("Imported {count} bank(s) from {label}{problems}"));
    } else {
        switch_to_loaded(state, engine_handle, done);
        state.status_message = Some(format!("Loaded {label}{problems}"));
        if let Some(file) = file {
            remember_project(state, &file);
        }
    }
}

/// Add a loaded file's banks to the session, with its assets and the definitions and labels
/// of the parameters they read where the session has none. Returns how many banks.
fn import_loaded_banks(
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    ProjectLoad { project, loaded }: ProjectLoad,
) -> usize {
    for asset in &project.assets {
        if !state.imported_assets.contains(&asset.path) {
            state.imported_assets.push(asset.path.clone());
        }
    }
    for (name, definition) in loaded.session.parameters {
        if !engine.session().parameters.contains_key(&name) {
            engine.send(EngineMessage::DefineParameter {
                name,
                definition: Some(definition),
            });
        }
    }
    for (name, labels) in loaded.session.parameter_labels {
        if !engine.session().parameter_labels.contains_key(&name) {
            engine.send(EngineMessage::SetParameterLabels { name, labels });
        }
    }
    let mut banks: Vec<opentone_runtime::Bank> = loaded.session.banks.into_values().collect();
    banks.sort_by_key(|b| b.id);
    let count = banks.len();
    // Together, so the rules, bridges and links between them are kept.
    engine.send(EngineMessage::AddBanks(banks));
    count
}

/// Replace the session with a loaded project, and restore what the editor saved with it:
/// its asset list, zoom and snapping, and the parameter values set to try out rules.
fn switch_to_loaded(
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    ProjectLoad { project, loaded }: ProjectLoad,
) {
    state.reset_for_new_session();
    state.imported_assets = project.assets.iter().map(|a| a.path.clone()).collect();
    state.saved_assets = state.imported_assets.clone();
    state.removed_assets.clear();
    state.relinked_assets.clear();
    if let Some(ui) = &project.ui_state {
        restore_view(state, ui, project.session.sample_rate);
    }
    engine.replace_session(loaded.session, loaded.active_cue);
    for (name, value) in project
        .ui_state
        .iter()
        .flat_map(|ui| ui.parameter_values.iter())
    {
        engine.set_parameter(name, *value);
    }
    // As the engine holds them (kept in range), so loading alone changes nothing.
    state.saved_parameter_values = engine.parameters_set();
    // At once, not when the engine's report comes round: a host may snapshot straight away.
    state.update_session(engine.session_info());
}

/// The zoom and snapping a project was saved with; its snap interval, saved at
/// `project_rate` (0: none, taken to be the engine's), rescaled to the editor's.
fn restore_view(
    state: &mut DawState,
    ui: &opentone_format::project::model::UiState,
    project_rate: u32,
) {
    if let Some(zoom) = ui.zoom {
        state.viewport.zoom = zoom.clamp(state.config.min_zoom, state.config.max_zoom);
    }
    if let Some(snap) = ui.snap_enabled {
        state.snap_enabled = snap;
    }
    if let Some(interval) = ui.snap_interval_samples {
        let project_rate = match project_rate {
            0 => state.sample_rate,
            rate => rate,
        };
        let rescaled = interval as u128 * state.sample_rate as u128 / project_rate as u128;
        state.snap_interval_samples = u64::try_from(rescaled).unwrap_or(u64::MAX).max(1);
    }
}

/// Put a project just loaded or saved at the top of the recent projects.
fn remember_project(state: &mut DawState, path: &std::path::Path) {
    if let Some(recent) = &mut state.recent
        && let Err(e) = recent.add(path)
    {
        state.status_message = Some(format!("Could not update the recent projects: {e}"));
    }
}

/// At startup: load the last project, if the recent projects say to and its file is there.
pub fn reopen_last_project(state: &mut DawState, engine: &opentone_runtime::AudioEngineHandle) {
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
