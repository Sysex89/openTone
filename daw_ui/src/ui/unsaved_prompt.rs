//! "Save changes?" before an action that would throw away unsaved edits: starting a new
//! project, loading another one, or closing the window.
//!
//! This module never sends `egui::ViewportCommand`s directly: [`should_intercept_close`] and
//! [`show`] report close decisions back to the host, so an embedded editor can handle tab or
//! document closing itself while the standalone host translates them to viewport commands.

use crate::AudioEngineHandle;
use opentone_core::dialogs::FileDialogs;
use opentone_core::handlers::project;
use opentone_core::state::DawState;
use opentone_core::state::GuardedAction;

/// What the question says `action` is about to do.
fn before(action: &GuardedAction) -> &'static str {
    match action {
        GuardedAction::NewProject => "starting a new project",
        GuardedAction::LoadProject | GuardedAction::LoadPath(_) => "loading another project",
        GuardedAction::CloseWindow => "closing",
    }
}

/// Do `action` now if nothing is unsaved; otherwise ask first. Returns `true` if a
/// [`GuardedAction::CloseWindow`] was confirmed immediately.
pub fn request(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    action: GuardedAction,
) -> bool {
    if project::is_modified(state, engine) {
        state.unsaved_prompt = Some(action);
        false
    } else {
        perform(state, engine, dialogs, action)
    }
}

/// If `close_requested` and the editor holds unsaved edits (and has not already confirmed
/// closing), open the "save changes?" prompt and return `true` so the host can cancel the
/// close until the user answers.
pub fn should_intercept_close(
    state: &mut DawState,
    engine: &AudioEngineHandle,
    close_requested: bool,
) -> bool {
    if close_requested && !state.close_confirmed && project::is_modified(state, engine) {
        state.unsaved_prompt = Some(GuardedAction::CloseWindow);
        true
    } else {
        false
    }
}

/// Show the question while one is pending: Save (then go on, unless the save did not
/// happen), Don't Save (go on), or Cancel. Returns `true` when the user confirms a pending
/// [`GuardedAction::CloseWindow`].
pub fn show(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
) -> bool {
    let Some(action) = state.unsaved_prompt.clone() else {
        return false;
    };
    let name = project::project_name(state);
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("unsaved_prompt")).show(ctx, |ui| {
        ui.set_max_width(360.0);
        ui.heading("Unsaved changes");
        ui.label(format!(
            "Save changes to {name} before {}?",
            before(&action)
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
        return false;
    };
    state.unsaved_prompt = None;
    match answer {
        Answer::Save => {
            opentone_core::handlers::project::save_project(state, engine, dialogs, false);
            // A cancelled file dialog or a failed write leaves the edits unsaved: stop here
            // (a failure is reported in the status bar).
            if !project::is_modified(state, engine) {
                perform(state, engine, dialogs, action)
            } else {
                false
            }
        }
        Answer::Discard => perform(state, engine, dialogs, action),
        Answer::Cancel => false,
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
    dialogs: &dyn FileDialogs,
    action: GuardedAction,
) -> bool {
    match action {
        GuardedAction::NewProject => {
            opentone_core::handlers::project::new_project(state, engine);
            false
        }
        GuardedAction::LoadProject => {
            opentone_core::handlers::project::pick_and_load_project(state, engine, dialogs);
            false
        }
        GuardedAction::LoadPath(path) => {
            if let Err(e) =
                opentone_core::handlers::project::start_project_load(state, engine, path, false)
            {
                state.status_message = Some(format!("Load failed: {e}"));
            }
            false
        }
        GuardedAction::CloseWindow => {
            state.close_confirmed = true;
            true
        }
    }
}
