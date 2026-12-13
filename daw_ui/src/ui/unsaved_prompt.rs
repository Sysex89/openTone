//! "Save changes?" before an action that would throw away unsaved edits: starting a new
//! project, loading another one, or closing the window.

use crate::AudioEngineHandle;
use daw_core::dialogs::FileDialogs;
use daw_core::handlers::project;
use daw_core::state::DawState;
use daw_core::state::GuardedAction;
use eframe::egui;

/// What the question says `action` is about to do.
fn before(action: &GuardedAction) -> &'static str {
    match action {
        GuardedAction::NewProject => "starting a new project",
        GuardedAction::LoadProject | GuardedAction::LoadPath(_) => "loading another project",
        GuardedAction::CloseWindow => "closing",
    }
}

/// Do `action` now if nothing is unsaved; otherwise ask first.
pub fn request(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
    action: GuardedAction,
) {
    if project::is_modified(state, engine) {
        state.unsaved_prompt = Some(action);
    } else {
        perform(state, engine, dialogs, ctx, action);
    }
}

/// Stop the window from closing while it holds unsaved edits, and ask instead. Call before
/// anything else in the frame.
pub fn intercept_close(state: &mut DawState, engine: &AudioEngineHandle, ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().close_requested())
        && !state.close_confirmed
        && project::is_modified(state, engine)
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        state.unsaved_prompt = Some(GuardedAction::CloseWindow);
    }
}

/// Show the question while one is pending: Save (then go on, unless the save did not
/// happen), Don't Save (go on), or Cancel.
pub fn show(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
) {
    let Some(action) = state.unsaved_prompt.clone() else {
        return;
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
        return;
    };
    state.unsaved_prompt = None;
    match answer {
        Answer::Save => {
            daw_core::handlers::project::save_project(state, engine, dialogs, false);
            // A cancelled file dialog or a failed write leaves the edits unsaved: stop here
            // (a failure is reported in the status bar).
            if !project::is_modified(state, engine) {
                perform(state, engine, dialogs, ctx, action);
            }
        }
        Answer::Discard => perform(state, engine, dialogs, ctx, action),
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
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
    action: GuardedAction,
) {
    match action {
        GuardedAction::NewProject => daw_core::handlers::project::new_project(state, engine),
        GuardedAction::LoadProject => {
            daw_core::handlers::project::pick_and_load_project(state, engine, dialogs)
        }
        GuardedAction::LoadPath(path) => {
            if let Err(e) =
                daw_core::handlers::project::start_project_load(state, engine, path, false)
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
