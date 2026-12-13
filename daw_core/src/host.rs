//! UI-agnostic host facade for driving the openTone editor from any frontend (GPUI, `egui`,
//! headless tools, or tests) without depending on a UI toolkit.
//!
//! Hosts that build their own UI over [`opentone_core`](crate) can hold an [`EditorHost`] (or
//! call [`tick`] directly on a [`DawState`]), share one [`AudioEngineHandle`] between the
//! editor and in-editor playtesting, manage project persistence through
//! [`EditorHost::snapshot_project`] / [`EditorHost::load_project`] /
//! [`EditorHost::mark_saved`], and inspect named entities via [`EditorHost::catalog`].

use std::path::{Path, PathBuf};

use opentone_format::project::model::Project;
use opentone_format::{BankCatalog, SessionCatalog, StateGroupCatalog};
use opentone_runtime::{AudioEngineHandle, ElementActivity, SessionInfo};

use crate::handlers::{
    assets::import_paths, drag_drop::place_dropped_files, engine_events::handle_engine_events,
    project,
};
use crate::state::DawState;
use crate::utils::geometry::Pos;

/// Per-frame UI-agnostic state update: drains engine events into `state`, advances waveform
/// overview jobs, and refreshes playback activity for the current cue.
pub fn tick(state: &mut DawState, engine: &mut AudioEngineHandle) {
    handle_engine_events(state, engine);
    update_waveforms(state, engine);
    update_activity(state, engine);
}

/// Copy from the engine what the current cue's elements are doing in playback.
pub fn update_activity(state: &mut DawState, engine: &AudioEngineHandle) {
    state.element_activity.clear();
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let Some(cue) = state.current_cue() else {
        return;
    };
    let activity: Vec<_> = cue
        .layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .map(|e| (e.id, engine.element_activity(bank_id, cue_id, e.id)))
        .filter(|(_, a)| *a != ElementActivity::default())
        .collect();
    state.element_activity.extend(activity);
}

/// Collect finished waveform overviews and start them for the current cue's clips.
pub fn update_waveforms(state: &mut DawState, engine: &AudioEngineHandle) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let Some(cue) = engine
        .session()
        .get_bank(bank_id)
        .and_then(|b| b.get_cue(cue_id))
    else {
        return;
    };
    let clips = cue
        .layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .flat_map(|e| e.clips.iter())
        .filter_map(|clip| Some((clip.asset_id.as_str(), clip.data.as_ref()?)));
    state.waveforms.update(clips);
}

/// The current project name (`"Untitled"` before a path is set), suffixed with `"*"` while
/// [`project::is_modified`] is true — suited for a host tab label.
pub fn tab_title(state: &DawState, engine: &AudioEngineHandle) -> String {
    format!(
        "{}{}",
        project::project_name(state),
        if project::is_modified(state, engine) {
            "*"
        } else {
            ""
        }
    )
}

/// Import `paths` dropped from a file manager, placing them onto the track at `pointer` (if
/// any, in editor timeline coordinates), and write a summary to `state.status_message`.
pub fn import_dropped_files(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    paths: impl IntoIterator<Item = PathBuf>,
    pointer: Option<Pos>,
) {
    let report = import_paths(state, paths);
    let mut message = report.message();
    if let Some(pos) = pointer
        && let Some(placed) = place_dropped_files(state, engine, pos, &report.files)
    {
        message = format!("{message}; {placed}");
    }
    state.status_message = Some(message);
}

/// Build a lightweight read-only [`SessionCatalog`] from a live [`SessionInfo`] snapshot.
pub fn session_catalog(session: &SessionInfo) -> SessionCatalog {
    let banks = session
        .banks
        .iter()
        .map(|bank| BankCatalog {
            name: bank.name.clone(),
            cues: bank.cue_infos.iter().map(|c| c.name.clone()).collect(),
        })
        .collect();
    let state_groups = session
        .state_groups
        .iter()
        .map(|group| StateGroupCatalog {
            name: group.name.clone(),
            states: group.states.iter().map(|s| s.name.clone()).collect(),
        })
        .collect();
    let parameters = session.parameters.iter().map(|p| p.name.clone()).collect();
    let buses = session.buses.iter().map(|b| b.name.clone()).collect();
    SessionCatalog {
        banks,
        buses,
        state_groups,
        parameters,
    }
}

/// UI-agnostic openTone editor host holding [`DawState`] and an optional `asset_root` for
/// portable project-relative paths.
///
/// Any host (GPUI, `egui`, CLI tools, or tests) can own an `EditorHost`, call [`Self::tick`]
/// each frame with its [`AudioEngineHandle`], and delegate project snapshots, loading,
/// runtime exports, file drops, and catalog queries through it.
pub struct EditorHost {
    state: DawState,
    asset_root: Option<PathBuf>,
}

impl EditorHost {
    /// Create a new editor host for an engine running at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        Self::with_asset_root(sample_rate, None)
    }

    /// Create a new editor host with an optional `asset_root` for portable project-relative
    /// asset paths.
    pub fn with_asset_root(sample_rate: u32, asset_root: Option<PathBuf>) -> Self {
        Self {
            state: DawState::new(sample_rate),
            asset_root,
        }
    }

    /// Direct read access to the underlying editor state.
    pub fn state(&self) -> &DawState {
        &self.state
    }

    /// Direct mutable access to the underlying editor state.
    pub fn state_mut(&mut self) -> &mut DawState {
        &mut self.state
    }

    /// Root directory used to rebase asset paths on snapshot/load, if configured.
    pub fn asset_root(&self) -> Option<&Path> {
        self.asset_root.as_deref()
    }

    /// Update the root directory used to rebase asset paths on snapshot/load.
    pub fn set_asset_root(&mut self, asset_root: Option<PathBuf>) {
        self.asset_root = asset_root;
    }

    /// Per-frame state update: drains engine events, advances waveform overview jobs, and
    /// refreshes playback activity.
    pub fn tick(&mut self, engine: &mut AudioEngineHandle) {
        tick(&mut self.state, engine);
    }

    /// Whether the audio session, asset list, or test parameter values have unsaved edits.
    pub fn is_modified(&self, engine: &AudioEngineHandle) -> bool {
        project::is_modified(&self.state, engine)
    }

    /// The current project name (`"Untitled"` before a path is set), suffixed with `"*"`
    /// while [`Self::is_modified`] is true — suited for a host tab label.
    pub fn tab_title(&self, engine: &AudioEngineHandle) -> String {
        tab_title(&self.state, engine)
    }

    /// Lightweight read-only catalog of banks, cues, buses, state groups, and parameters in
    /// the current session, if one is loaded.
    pub fn catalog(&self) -> Option<SessionCatalog> {
        self.state.session.as_ref().map(session_catalog)
    }

    /// Reset to an empty project.
    pub fn new_project(&mut self, engine: &mut AudioEngineHandle) {
        project::new_project(&mut self.state, engine);
    }

    /// Build a [`Project`] snapshot of the current session, rebasing paths inside
    /// [`Self::asset_root`] to portable relative paths when configured.
    pub fn snapshot_project(&self) -> Option<Project> {
        self.snapshot_project_with_root(self.asset_root.as_deref())
    }

    /// Build a [`Project`] snapshot using an explicit `asset_root` override.
    pub fn snapshot_project_with_root(&self, asset_root: Option<&Path>) -> Option<Project> {
        project::snapshot_project(&self.state, asset_root)
    }

    /// Load an in-memory [`Project`] synchronously into the editor and engine, resolving
    /// relative asset paths against [`Self::asset_root`] when set. Returns any non-fatal
    /// load warnings (e.g. missing audio files).
    pub fn load_project(
        &mut self,
        engine: &mut AudioEngineHandle,
        project: Project,
    ) -> Vec<String> {
        let root = self.asset_root.clone();
        self.load_project_with_root(engine, project, root.as_deref())
    }

    /// Load an in-memory [`Project`] synchronously using an explicit `asset_root` override.
    pub fn load_project_with_root(
        &mut self,
        engine: &mut AudioEngineHandle,
        project: Project,
        asset_root: Option<&Path>,
    ) -> Vec<String> {
        project::load_project_from_model(&mut self.state, engine, project, asset_root, None)
    }

    /// Start loading an in-memory [`Project`] on a background thread; [`Self::tick`] installs
    /// it once audio decoding finishes.
    pub fn start_load_project(
        &mut self,
        engine: &AudioEngineHandle,
        project: Project,
        label: impl Into<String>,
    ) -> Result<(), String> {
        let root = self.asset_root.clone();
        self.start_load_project_with_root(engine, project, root.as_deref(), label)
    }

    /// Start loading an in-memory [`Project`] on a background thread using an explicit
    /// `asset_root` override.
    pub fn start_load_project_with_root(
        &mut self,
        engine: &AudioEngineHandle,
        project: Project,
        asset_root: Option<&Path>,
        label: impl Into<String>,
    ) -> Result<(), String> {
        project::start_project_load_from_model(&mut self.state, engine, project, asset_root, label)
            .map_err(|e| format!("{e:#}"))
    }

    /// Mark the current state as saved (clears [`Self::is_modified`]). Call after the host
    /// persists [`Self::snapshot_project`].
    pub fn mark_saved(&mut self, engine: &mut AudioEngineHandle) {
        project::mark_saved(&mut self.state, engine);
    }

    /// Build and write a runtime `.otex` export bundle (plus sidecar audio and diagnostics
    /// JSON) directly to `path`, without opening a file dialog.
    pub fn export_runtime(&self, path: &Path) -> Result<Option<String>, String> {
        project::export_runtime_to_path(&self.state, path).map_err(|e| format!("{e:#}"))
    }

    /// Route files dropped onto the host window into the audio editor (adding them to Assets
    /// and, if `pointer` falls over the timeline, placing them onto that track).
    pub fn import_dropped_files(
        &mut self,
        engine: &mut AudioEngineHandle,
        paths: impl IntoIterator<Item = PathBuf>,
        pointer: Option<Pos>,
    ) {
        import_dropped_files(&mut self.state, engine, paths, pointer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentone_runtime::{EngineMessage, ParameterDef, create_engine};

    #[test]
    fn editor_host_ticks_snapshots_and_builds_catalog() {
        let (mut engine, _audio) = create_engine(48_000, 2);
        let mut host = EditorHost::new(48_000);
        host.tick(&mut engine);
        assert_eq!(host.tab_title(&engine), "Untitled");
        assert!(!host.is_modified(&engine));

        engine.send(EngineMessage::CreateBank {
            name: "Music".into(),
            load_priority: opentone_runtime::LoadPriority::Essential,
        });
        engine.send(EngineMessage::DefineParameter {
            name: "tension".into(),
            definition: Some(ParameterDef::default()),
        });
        engine.send(EngineMessage::AddStateGroup {
            name: "Mood".into(),
        });
        host.tick(&mut engine);

        assert!(host.is_modified(&engine));
        assert_eq!(host.tab_title(&engine), "Untitled*");

        let catalog = host.catalog().expect("session catalog");
        assert!(catalog.has_bank("Music"));
        assert!(catalog.has_parameter("tension"));
        assert!(catalog.has_state_group("Mood"));

        let project = host.snapshot_project().expect("project snapshot");
        assert_eq!(
            project.catalog().bank_names().collect::<Vec<_>>(),
            catalog.bank_names().collect::<Vec<_>>()
        );
        assert!(project.catalog().has_parameter("tension"));
        assert!(project.catalog().has_state_group("Mood"));

        host.mark_saved(&mut engine);
        assert!(!host.is_modified(&engine));
        assert_eq!(host.tab_title(&engine), "Untitled");
    }
}
