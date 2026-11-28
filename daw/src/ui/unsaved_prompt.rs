//! "Save changes?" before an action that would throw away unsaved edits: starting a new
//! project, loading another one, or closing the window.

use crate::{AudioEngineHandle, state::DawState};
use eframe::egui;

/// An action that replaces or ends the session, so asks first if there are unsaved edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardedAction {
    NewProject,
    /// Ask for a project file and load it.
    LoadProject,
    /// Load this project file (from the recent projects).
    LoadPath(std::path::PathBuf),
    CloseWindow,
}

impl GuardedAction {
    fn before(&self) -> &'static str {
        match self {
            GuardedAction::NewProject => "starting a new project",
            GuardedAction::LoadProject | GuardedAction::LoadPath(_) => "loading another project",
            GuardedAction::CloseWindow => "closing",
        }
    }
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

/// Do `action` now if nothing is unsaved; otherwise ask first.
pub fn request(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ctx: &egui::Context,
    action: GuardedAction,
) {
    if is_modified(state, engine) {
        state.unsaved_prompt = Some(action);
    } else {
        perform(state, engine, ctx, action);
    }
}

/// Stop the window from closing while it holds unsaved edits, and ask instead. Call before
/// anything else in the frame.
pub fn intercept_close(state: &mut DawState, engine: &AudioEngineHandle, ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().close_requested())
        && !state.close_confirmed
        && is_modified(state, engine)
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        state.unsaved_prompt = Some(GuardedAction::CloseWindow);
    }
}

/// Show the question while one is pending: Save (then go on, unless the save did not
/// happen), Don't Save (go on), or Cancel.
pub fn show(state: &mut DawState, engine: &mut AudioEngineHandle, ctx: &egui::Context) {
    let Some(action) = state.unsaved_prompt.clone() else {
        return;
    };
    let name = project_name(state);
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("unsaved_prompt")).show(ctx, |ui| {
        ui.set_max_width(360.0);
        ui.heading("Unsaved changes");
        ui.label(format!(
            "Save changes to {name} before {}?",
            action.before()
        ));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                answer = Some(Answer::Save);
            }
            if ui.button("Don't Save").clicked() {
                answer = Some(Answer::Discard);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(Answer::Cancel);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(Answer::Cancel); // Escape or a click outside
    }
    let Some(answer) = answer else {
        return;
    };
    state.unsaved_prompt = None;
    match answer {
        Answer::Save => {
            crate::handlers::project::save_project(state, engine, false);
            // A cancelled file dialog or a failed write leaves the edits unsaved: stop here
            // (a failure is reported in the status bar).
            if !is_modified(state, engine) {
                perform(state, engine, ctx, action);
            }
        }
        Answer::Discard => perform(state, engine, ctx, action),
        Answer::Cancel => {}
    }
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

fn perform(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ctx: &egui::Context,
    action: GuardedAction,
) {
    match action {
        GuardedAction::NewProject => crate::handlers::project::new_project(state, engine),
        GuardedAction::LoadProject => {
            crate::handlers::project::pick_and_load_project(state, engine)
        }
        GuardedAction::LoadPath(path) => {
            if let Err(e) = crate::handlers::project::start_project_load(state, engine, path, false)
            {
                state.status_message = Some(format!("Load failed: {e}"));
            }
        }
        GuardedAction::CloseWindow => {
            state.close_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
