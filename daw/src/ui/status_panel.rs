use crate::handlers::project::project_name;
use crate::handlers::project::{attempt_export, save_project};
use crate::state::DawState;
use crate::state::GuardedAction;
use crate::ui::icons::Icon;
use crate::ui::unsaved_prompt;
use crate::utils::time_format::format_time;
use eframe::egui;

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
                let modified = crate::handlers::project::is_modified(state, engine_handle);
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
