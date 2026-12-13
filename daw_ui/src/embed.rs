//! High-level facade for embedding the openTone audio editor inside another `egui`
//! application (such as a game engine's own editor).
//!
//! The host owns the [`AudioEngineHandle`] (so it can share one engine between the editor
//! and in-editor playtesting), decides where each pane lives (dock tabs, windows, sidebars),
//! gates [`AudioEditor::handle_shortcuts`] on pane focus, and owns project persistence via
//! [`AudioEditor::snapshot_project`], [`AudioEditor::load_project`], and
//! [`AudioEditor::mark_saved`].

use std::path::{Path, PathBuf};

use daw_core::dialogs::FileDialogs;
use daw_core::handlers::project;
use daw_core::state::DawState;
use file_format::project::model::Project;
use runtime::AudioEngineHandle;

use crate::app::{self, OverlayOutcome, ShortcutOptions};
use crate::ui::asset_browser::AssetBrowser;
use crate::ui::bank_browser::BankBrowser;
use crate::ui::game_panel;
use crate::ui::inspector::Inspector;
use crate::ui::status_panel::{StatusOptions, StatusPanel};
use crate::ui::theme::{self, Theme};

/// Options controlling how an embedded [`AudioEditor`] integrates with its host editor.
#[derive(Debug, Clone)]
pub struct EmbedConfig {
    /// Root directory for portable project-relative asset paths. When set,
    /// [`AudioEditor::snapshot_project`] rebases paths inside this folder to relative paths
    /// and [`AudioEditor::load_project`] / [`AudioEditor::start_load_project`] resolve
    /// relative paths back against it.
    pub asset_root: Option<PathBuf>,
    /// Which keyboard shortcuts [`AudioEditor::handle_shortcuts`] may consume. Defaults to
    /// [`ShortcutOptions::embedded`] (`Ctrl+S` left to the host).
    pub shortcuts: ShortcutOptions,
    /// Which standalone sections [`AudioEditor::show_status`] includes. Defaults to
    /// [`StatusOptions::embedded`] (standalone project & live-link controls hidden).
    pub status: StatusOptions,
    /// Optional explicit colour palette. When `None`, the editor adapts to the host's
    /// `egui::Visuals` automatically.
    pub theme: Option<Theme>,
}

impl Default for EmbedConfig {
    fn default() -> Self {
        Self {
            asset_root: None,
            shortcuts: ShortcutOptions::embedded(),
            status: StatusOptions::embedded(),
            theme: None,
        }
    }
}

/// Embeddable openTone editor holding [`DawState`] and [`EmbedConfig`], borrowing the host's
/// [`AudioEngineHandle`] and [`FileDialogs`] on each call.
pub struct AudioEditor {
    state: DawState,
    config: EmbedConfig,
    /// Whether [`Self::tick`] installed `config.theme` on the context, so that it takes the
    /// theme away again once the host sets `theme` back to `None` (and leaves alone one the
    /// host installed itself).
    theme_installed: bool,
}

impl AudioEditor {
    /// Create a new embedded editor for an engine running at `sample_rate` Hz with default
    /// embedded options ([`EmbedConfig::default`]).
    pub fn new(sample_rate: u32) -> Self {
        Self::with_config(sample_rate, EmbedConfig::default())
    }

    /// Create a new embedded editor with explicit [`EmbedConfig`].
    pub fn with_config(sample_rate: u32, config: EmbedConfig) -> Self {
        Self {
            state: DawState::new(sample_rate),
            config,
            theme_installed: false,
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

    /// Current embedding configuration.
    pub fn config(&self) -> &EmbedConfig {
        &self.config
    }

    /// Mutable embedding configuration (e.g. to update `asset_root` when switching host
    /// projects, or swap `theme`).
    pub fn config_mut(&mut self) -> &mut EmbedConfig {
        &mut self.config
    }

    /// Whether the audio session, asset list, or test parameter values have unsaved edits.
    pub fn is_modified(&self, engine: &AudioEngineHandle) -> bool {
        project::is_modified(&self.state, engine)
    }

    /// The current project name (`"Untitled"` before a path is set), suffixed with `"*"`
    /// while [`Self::is_modified`] is true — suited for a host tab label.
    pub fn tab_title(&self, engine: &AudioEngineHandle) -> String {
        format!(
            "{}{}",
            project::project_name(&self.state),
            if self.is_modified(engine) { "*" } else { "" }
        )
    }

    // ---------- Host-managed project lifecycle ----------

    /// Reset to an empty project.
    pub fn new_project(&mut self, engine: &mut AudioEngineHandle) {
        project::new_project(&mut self.state, engine);
    }

    /// Build a [`Project`] snapshot of the current session. If [`EmbedConfig::asset_root`] is
    /// set, asset and clip paths inside it are rewritten to portable relative paths.
    pub fn snapshot_project(&self) -> Option<Project> {
        project::snapshot_project(&self.state, self.config.asset_root.as_deref())
    }

    /// Load an in-memory [`Project`] synchronously into the editor and engine, resolving
    /// relative asset paths against [`EmbedConfig::asset_root`] when set. Returns any
    /// non-fatal load warnings (e.g. missing audio files).
    pub fn load_project(
        &mut self,
        engine: &mut AudioEngineHandle,
        project: Project,
    ) -> Vec<String> {
        project::load_project_from_model(
            &mut self.state,
            engine,
            project,
            self.config.asset_root.as_deref(),
            None,
        )
    }

    /// Start loading an in-memory [`Project`] on a background thread; [`Self::tick`] installs
    /// it once audio decoding finishes.
    pub fn start_load_project(
        &mut self,
        engine: &AudioEngineHandle,
        project: Project,
        label: impl Into<String>,
    ) -> Result<(), String> {
        project::start_project_load_from_model(
            &mut self.state,
            engine,
            project,
            self.config.asset_root.as_deref(),
            label,
        )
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
        pointer: Option<egui::Pos2>,
    ) {
        AssetBrowser::import_dropped_files(&mut self.state, engine, paths, pointer);
    }

    // ---------- Per-frame egui hooks ----------

    /// Drain engine events, advance waveform overviews, refresh playback activity, and apply
    /// [`EmbedConfig::theme`] if configured (or take it away once it is set back to
    /// `None`). Call once per frame before drawing panes.
    pub fn tick(&mut self, engine: &mut AudioEngineHandle, ctx: &egui::Context) {
        if let Some(t) = &self.config.theme {
            theme::set(ctx, t.clone());
            self.theme_installed = true;
        } else if std::mem::take(&mut self.theme_installed) {
            theme::clear(ctx);
        }
        app::tick(&mut self.state, engine, ctx);
    }

    /// Consume editor keyboard shortcuts according to [`EmbedConfig::shortcuts`]. Call only
    /// when an openTone pane has focus so shortcuts do not collide with other host tools.
    pub fn handle_shortcuts(
        &mut self,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ctx: &egui::Context,
    ) {
        app::toggle_shortcut_sheet(&mut self.state, ctx);
        if self.state.unsaved_prompt.is_none() && !self.state.shortcuts_open {
            app::handle_shortcuts_with(
                &mut self.state,
                engine,
                dialogs,
                self.config.shortcuts,
                ctx,
            );
        }
    }

    /// Draw the transport bar and timeline into any host `Ui`.
    pub fn show_timeline(&mut self, engine: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        app::show_timeline_pane(&mut self.state, engine, ui);
    }

    /// Draw the Banks & Cues browser into any host `Ui`.
    pub fn show_banks(
        &mut self,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        BankBrowser::show_contents(&mut self.state, engine, dialogs, ui);
    }

    /// Draw the Assets browser into any host `Ui`.
    pub fn show_assets(
        &mut self,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        AssetBrowser::show_contents(&mut self.state, engine, dialogs, None, ui);
    }

    /// Draw the Inspector into any host `Ui`.
    pub fn show_inspector(&mut self, engine: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        Inspector::show_contents(&mut self.state, engine, ui);
    }

    /// Draw the status/toolbar strip into any host `Ui` using [`EmbedConfig::status`].
    pub fn show_status(
        &mut self,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        StatusPanel::show_contents_with(&mut self.state, engine, dialogs, self.config.status, ui);
    }

    /// Draw the live-link game monitor into any host `Ui`.
    pub fn show_game_panel(&mut self, ui: &mut egui::Ui) {
        game_panel::show_contents(&mut self.state, ui);
    }

    /// Draw floating overlays (context menus, unsaved prompt modal, shortcut sheet, and the
    /// live-link connect window when open). Never sends `egui::ViewportCommand`s.
    pub fn show_overlays(
        &mut self,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ctx: &egui::Context,
    ) -> OverlayOutcome {
        game_panel::show_connect_dialog(&mut self.state, ctx);
        app::show_overlays(&mut self.state, engine, dialogs, ctx)
    }
}
