use crate::ui::icons::Icon;
use crate::ui::unsaved_prompt;
use opentone_core::dialogs::FileDialogs;
use opentone_core::handlers::project::project_name;
use opentone_core::handlers::project::{attempt_export, save_project};
use opentone_core::state::DawState;
use opentone_core::state::GuardedAction;
use opentone_core::utils::time_format::format_time;

/// How long a status message stays, in seconds.
pub const STATUS_SECONDS: f64 = 8.0;

/// Which sections [`StatusPanel::show_contents_with`] includes. Embedded hosts that manage
/// project files or live preview themselves can hide those controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusOptions {
    /// New Project, Save, Save As, Load Project, Recent, Export Runtime, and the project name.
    pub project_controls: bool,
    /// The "Connect to Game…" button / "Watching a game" indicator.
    pub live_link: bool,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            project_controls: true,
            live_link: true,
        }
    }
}

impl StatusOptions {
    /// Options suited for an embedded host that manages its own project files and preview.
    pub fn embedded() -> Self {
        Self {
            project_controls: false,
            live_link: false,
        }
    }
}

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
    /// Draw the status bar inside a bottom [`egui::Panel`].
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        parent: &mut egui::Ui,
    ) {
        egui::Panel::bottom("status_panel").show(parent, |ui| {
            Self::show_contents(state, engine_handle, dialogs, ui);
        });
    }

    /// Draw the status bar into any host `Ui` (such as a toolbar or bottom strip).
    pub fn show_contents(
        state: &mut DawState,
        engine_handle: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        Self::show_contents_with(state, engine_handle, dialogs, StatusOptions::default(), ui);
    }

    /// Draw the status bar into any host `Ui`, choosing which standalone sections to include.
    pub fn show_contents_with(
        state: &mut DawState,
        engine_handle: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        options: StatusOptions,
        ui: &mut egui::Ui,
    ) {
        ui.push_id("status_panel", |ui| {
            Self::contents(state, engine_handle, dialogs, options, ui);
        });
    }

    fn contents(
        state: &mut DawState,
        engine_handle: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        options: StatusOptions,
        ui: &mut egui::Ui,
    ) {
        let ctx = &ui.ctx().clone();
        expire_status(state, ctx.input(|i| i.time));
        ui.horizontal(|ui| {
            let selected = state.get_selected_path();
            if !selected.is_empty() {
                ui.label(selected);
                ui.separator();
            }
            ui.label(format_time(state.playhead_position, state.sample_rate));
            if options.project_controls {
                ui.separator();
                project_controls(ui, state, engine_handle, dialogs);
            }
            ui.separator();
            history_controls(ui, state, engine_handle);
            ui.separator();
            snap_controls(ui, state);
            problems(ui, state, engine_handle, dialogs);
            other_voices(ui, state, engine_handle);
            if options.live_link {
                ui.separator();
                if let Some(live) = &state.live {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot.center(), 4.0, egui::Color32::GREEN);
                    ui.label(format!(":{}", live.port));
                } else if ui.button("Connect to Game…").clicked() {
                    state.live_error = None;
                    state.connect_open = true;
                }
            }
            if engine_handle.loads_in_progress() > 0 || state.pending_project.is_some() {
                ui.separator();
                ui.spinner();
            }
            if let Some(msg) = state.status_message.clone() {
                ui.separator();
                ui.colored_label(ui.visuals().error_fg_color, &msg);
                if ui
                    .add(Icon::Close.button(ui, "Dismiss").small())
                    .on_hover_text("Dismiss")
                    .clicked()
                {
                    state.status_message = None;
                }
            }
        });
    }
}

/// The project's name and whether it has unsaved changes; New, Save, Save As, Load, the
/// recent projects, and Export Runtime.
fn project_controls(
    ui: &mut egui::Ui,
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
) {
    let modified = opentone_core::handlers::project::is_modified(state, engine);
    let mut name = project_name(state);
    if modified {
        name.push('*');
    }
    ui.label(name);
    if ui.button("New Project").clicked() {
        unsaved_prompt::request(state, engine, dialogs, GuardedAction::NewProject);
    }
    if ui.button("Save").clicked() {
        save_project(state, engine, dialogs, false);
    }
    if ui.button("Save As").clicked() {
        save_project(state, engine, dialogs, true);
    }
    if ui.button("Load Project").clicked() {
        unsaved_prompt::request(state, engine, dialogs, GuardedAction::LoadProject);
    }
    ui.menu_button("Recent", |ui| recent_menu(state, engine, dialogs, ui));
    if ui.button("Export Runtime").clicked() {
        match attempt_export(state, dialogs) {
            Ok(_) => state.status_message = None,
            Err(e) => state.status_message = Some(format!("Export failed: {e}")),
        }
    }
}

/// Undo, Redo, and the shortcut list.
fn history_controls(
    ui: &mut egui::Ui,
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
) {
    let (can_undo, can_redo) = state
        .session
        .as_ref()
        .map_or((false, false), |s| (s.can_undo, s.can_redo));
    if ui
        .add_enabled(can_undo, egui::Button::new("Undo"))
        .clicked()
    {
        opentone_core::handlers::commands::step_history(state, engine, true);
    }
    if ui
        .add_enabled(can_redo, egui::Button::new("Redo"))
        .clicked()
    {
        opentone_core::handlers::commands::step_history(state, engine, false);
    }
    if ui.button("?").on_hover_text("Shortcuts").clicked() {
        state.shortcuts_open = true;
    }
}

/// Snapping: on or off, to what, and the grid's interval whenever the grid is what snaps
/// (chosen, or standing in for beats and bars in a cue with no tempo).
fn snap_controls(ui: &mut egui::Ui, state: &mut DawState) {
    use opentone_core::state::SnapTo;
    let snap_cb = ui.checkbox(&mut state.snap_enabled, "Snap");
    if !state.snap_enabled {
        return;
    }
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
        .labelled_by(snap_cb.id);
    if state.snap_to == SnapTo::Grid || !has_tempo {
        let rate = state.sample_rate as f32;
        let mut interval_ms = state.snap_interval_samples as f32 / rate * 1000.0;
        let slider = egui::Slider::new(&mut interval_ms, 5.0..=1000.0)
            .logarithmic(true)
            .text("ms");
        if ui.add(slider).changed() {
            state.snap_interval_samples = ((interval_ms.max(1.0) / 1000.0 * rate) as u64).max(1);
        }
    }
}

/// No audio output, and audio files that are missing (with a way to find them).
fn problems(
    ui: &mut egui::Ui,
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
) {
    if let Some(reason) = &state.audio_output_error {
        ui.separator();
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("No audio output: {reason}"),
        );
    }
    let missing = state
        .session
        .as_ref()
        .map(|s| s.missing_files.clone())
        .unwrap_or_default();
    if let Some(first) = missing.first() {
        ui.separator();
        let warning = ui.visuals().error_fg_color;
        ui.add(Icon::Warning.image(warning));
        ui.colored_label(warning, format!("{} missing", missing.len()));
        if ui.button("Locate…").clicked() {
            opentone_core::handlers::commands::locate_missing(state, engine, dialogs, first);
        }
    }
}

/// The voices playing besides the music, each with a stop button, and a change of cue on
/// its way.
fn other_voices(
    ui: &mut egui::Ui,
    state: &DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
) {
    let cue_name = |(bank_id, cue_id): (u64, u64)| {
        state
            .banks
            .iter()
            .find(|b| b.id == bank_id)
            .and_then(|b| b.cue_infos.iter().find(|c| c.id == cue_id))
            .map(|c| c.name.clone())
    };
    let voices: Vec<(opentone_runtime::VoiceId, (u64, u64))> = engine
        .voices()
        .iter()
        .map(|(&voice, &key)| (voice, key))
        .collect();
    if !voices.is_empty() {
        ui.separator();
    }
    for (voice, key) in voices {
        let name = cue_name(key).unwrap_or_default();
        ui.label(&name);
        if ui
            .add(Icon::Close.button(ui, &format!("Stop {name}")).small())
            .on_hover_text(format!("Stop {name}"))
            .clicked()
        {
            engine.stop_voice(voice);
        }
    }
    if let Some(key) = engine.pending_cue() {
        let name = cue_name(key).unwrap_or_default();
        ui.separator();
        ui.colored_label(ui.visuals().selection.bg_fill, format!("-> {name}"));
    }
}

/// The recent projects (opening one asks to save changes first), clearing the ones whose
/// files are gone, and whether to reopen the last at startup.
fn recent_menu(
    state: &mut DawState,
    engine: &mut opentone_runtime::AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ui: &mut egui::Ui,
) {
    let Some(recent) = &state.recent else {
        return;
    };
    let projects = recent.projects().to_vec();
    let mut reopen = recent.reopen_last();
    let mut open = None;
    let mut missing = 0;
    for path in &projects {
        let exists = path.is_file();
        missing += usize::from(!exists);
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let button = ui.add_enabled(exists, egui::Button::new(name));
        if button.clicked() {
            open = Some(path.clone());
            ui.close();
        }
    }
    if !projects.is_empty() {
        ui.separator();
    }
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
        unsaved_prompt::request(state, engine, dialogs, GuardedAction::LoadPath(path));
    }
}
