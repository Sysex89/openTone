//! Frame driver and standalone panel layout for the `egui` editor.
//!
//! Embedded hosts (a game's own editor, with docks or tabs) can drive the editor piece by
//! piece:
//! 1. Call [`tick`] each frame to poll the engine, advance waveform overviews, and install the
//!    bundled SVG icons.
//! 2. Call [`handle_shortcuts`] when an openTone pane has keyboard focus.
//! 3. Draw whichever panes fit the host's layout using each panel's `show_contents` (and
//!    [`show_timeline_pane`] for transport + timeline).
//! 4. Call [`show_overlays`] once per frame for context menus and modals.
//!
//! Standalone hosts (such as `daw_app`) and tests can call [`draw_ui`] (or [`draw_ui_with`])
//! to draw the full root-window layout in one step.

use crate::{
    AudioEngineHandle,
    ui::{
        asset_browser::AssetBrowser, bank_browser::BankBrowser, context_menu::ContextMenu,
        inspector::Inspector, status_panel::StatusPanel, timeline::Timeline,
        transport_controls::TransportControls, unsaved_prompt,
    },
};
use daw_core::{
    dialogs::FileDialogs,
    handlers::{commands, engine_events::handle_engine_events},
    state::DawState,
};

/// Optional platform hints a desktop host can supply to [`draw_ui_with`].
#[derive(Debug, Default, Clone)]
pub struct HostHints {
    /// Native pointer position in window points, for hosts whose windowing backend does not
    /// attach a position to OS file drops.
    pub pointer_in_window: Option<egui::Pos2>,
    /// If OS file drops are unavailable (e.g. native Wayland), a `(short_label, hover_text)`
    /// hint shown in the Assets pane instead of the default drop prompt.
    pub file_drops_unavailable: Option<(String, String)>,
}

/// Which keyboard shortcuts [`handle_shortcuts_with`] may consume. Embedded hosts that own
/// project saving (`Ctrl+S` / `Ctrl+Shift+S`) or history (`Ctrl+Z` / `Ctrl+Y`) can disable
/// those groups so openTone does not steal them from the host editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutOptions {
    /// `Ctrl+S` (Save) and `Ctrl+Shift+S` (Save As).
    pub save: bool,
    /// `Ctrl+Z` (Undo) and `Ctrl+Shift+Z` / `Ctrl+Y` (Redo).
    pub history: bool,
    /// `Space` (play/pause) and `Home` / `Enter` (return to start).
    pub playback: bool,
    /// `Delete` / `Backspace`, `Ctrl+D`, `Ctrl+C`, `Ctrl+X`, `Ctrl+V`, `M`.
    pub editing: bool,
}

impl Default for ShortcutOptions {
    fn default() -> Self {
        Self {
            save: true,
            history: true,
            playback: true,
            editing: true,
        }
    }
}

impl ShortcutOptions {
    /// Shortcuts suited for an embedded host that owns `Ctrl+S` / Save itself.
    pub fn embedded() -> Self {
        Self {
            save: false,
            ..Self::default()
        }
    }
}

/// Host-level signals returned by [`show_overlays`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OverlayOutcome {
    /// `true` when the user confirmed a pending [`daw_core::state::GuardedAction::CloseWindow`]
    /// in the "save changes?" modal.
    pub close_confirmed: bool,
}

/// Per-frame state update without drawing any panel: installs the bundled SVG icon loader,
/// drains engine events into `state`, advances waveform jobs, and refreshes playback activity.
pub fn tick(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ctx: &egui::Context) {
    crate::ui::icons::install(ctx);
    handle_engine_events(state, engine_handle);
    update_waveforms(state, engine_handle);
    update_activity(state, engine_handle);
}

/// Draw the overlays that float above the panels: the right-click context menu, the "save
/// changes?" modal, and the `?` shortcut sheet. Never sends `egui::ViewportCommand`s: check
/// [`OverlayOutcome::close_confirmed`] if the host handles window/tab closing.
pub fn show_overlays(
    state: &mut DawState,
    engine_handle: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
) -> OverlayOutcome {
    ContextMenu::show(state, engine_handle, dialogs, ctx);
    let close_confirmed = unsaved_prompt::show(state, engine_handle, dialogs, ctx);
    crate::ui::shortcuts::show(state, ctx);
    OverlayOutcome { close_confirmed }
}

/// Draw the transport bar and timeline together into any host `Ui` (such as a dock tab or
/// central panel), clipping the timeline to the available rect.
pub fn show_timeline_pane(
    state: &mut DawState,
    engine_handle: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
) {
    ui.push_id("timeline_pane", |ui| {
        // A row wider than the panel widens the `ui`; the timeline keeps to the panel.
        let panel_right = ui.max_rect().right();
        TransportControls::show(state, engine_handle, ui);
        ui.separator();

        let mut timeline_area = ui.available_rect_before_wrap();
        timeline_area.max.x = timeline_area.max.x.min(panel_right);
        ui.scope_builder(egui::UiBuilder::new().max_rect(timeline_area), |ui| {
            Timeline::show(state, engine_handle, ui);
        });
    });
}

/// One frame of the standalone editor in the window's root `ui`, with default host hints.
pub fn draw_ui(
    state: &mut DawState,
    engine_handle: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ui: &mut egui::Ui,
) {
    draw_ui_with(state, engine_handle, dialogs, &HostHints::default(), ui);
}

/// One frame of the standalone editor in the window's root `ui`: tick engine state, intercept
/// window close, accept OS file drops, update the window title, handle shortcuts, and draw
/// every panel and overlay.
pub fn draw_ui_with(
    state: &mut DawState,
    engine_handle: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    hints: &HostHints,
    ui: &mut egui::Ui,
) {
    let ctx = &ui.ctx().clone();
    tick(state, engine_handle, ctx);
    let close_requested = ctx.input(|i| i.viewport().close_requested());
    if unsaved_prompt::should_intercept_close(state, engine_handle, close_requested) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    }
    AssetBrowser::accept_dropped_files(state, engine_handle, ctx, hints.pointer_in_window);
    update_window_title(state, engine_handle, ctx);
    // While "save changes?" is open, keys belong to it; while the shortcut list is, only `?`
    // and Escape (to close it) do anything.
    toggle_shortcut_sheet(state, ctx);
    if state.unsaved_prompt.is_none() && !state.shortcuts_open {
        handle_shortcuts(state, engine_handle, dialogs, ctx);
    }

    // Show UI components
    let drop_hint = hints
        .file_drops_unavailable
        .as_ref()
        .map(|(label, hover)| (label.as_str(), hover.as_str()));
    StatusPanel::show(state, engine_handle, dialogs, ui);
    crate::ui::game_panel::show(state, ui);
    BankBrowser::show(state, engine_handle, dialogs, ui);
    AssetBrowser::show_with_hint(state, engine_handle, dialogs, drop_hint, ui);
    Inspector::show(state, engine_handle, ui);
    let overlays = show_overlays(state, engine_handle, dialogs, ctx);
    if overlays.close_confirmed {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // Main content area
    egui::CentralPanel::default().show(ui, |ui| {
        show_timeline_pane(state, engine_handle, ui);
    });
}

/// Copy from the engine what the current cue's elements are doing in playback.
fn update_activity(state: &mut DawState, engine: &AudioEngineHandle) {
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
        .filter(|(_, a)| *a != runtime::ElementActivity::default())
        .collect();
    state.element_activity.extend(activity);
}

/// Collect finished waveform overviews and start them for the current cue's clips.
fn update_waveforms(state: &mut DawState, engine: &AudioEngineHandle) {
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

/// `"song.rgxproj* - Regxis"`: the project file name, marked while it has unsaved changes.
/// Embedded hosts can read this for a tab label without sending a `ViewportCommand::Title`.
pub fn desired_window_title(state: &DawState, engine: &AudioEngineHandle) -> String {
    let modified = daw_core::handlers::project::is_modified(state, engine);
    format!(
        "{}{} - Regxis",
        daw_core::handlers::project::project_name(state),
        if modified { "*" } else { "" }
    )
}

/// Update the root window title whenever [`desired_window_title`] changes.
pub fn update_window_title(state: &mut DawState, engine: &AudioEngineHandle, ctx: &egui::Context) {
    let title = desired_window_title(state, engine);
    if title != state.window_title {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
        state.window_title = title;
    }
}

/// Handle all editor keyboard shortcuts (equivalent to [`handle_shortcuts_with`] with
/// [`ShortcutOptions::default`]).
pub fn handle_shortcuts(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
) {
    handle_shortcuts_with(state, engine, dialogs, ShortcutOptions::default(), ctx);
}

/// Keyboard shortcuts (Cmd for Ctrl on macOS): Ctrl+S save, Ctrl+Shift+S save as, Ctrl+Z
/// undo, Ctrl+Shift+Z or Ctrl+Y redo, Space play/pause, Home or Enter return to start,
/// Delete or Backspace delete the selection, Ctrl+D duplicate it (Ctrl+Shift+D as links),
/// Ctrl+C / Ctrl+X copy or cut it, Ctrl+V paste at the playhead (Ctrl+Shift+V as links),
/// M add a marker at the playhead. The shortcut sheet (`ui::shortcuts`) lists them too.
///
/// Runs before any panel is drawn, so the keys it takes never reach a focused button (which
/// would otherwise click on Space or Enter as well). Use `options` to disable groups owned by
/// an embedded host.
pub fn handle_shortcuts_with(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    options: ShortcutOptions,
    ctx: &egui::Context,
) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let pressed = |modifiers, key| {
        ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
    };
    // The more specific shortcut first: Ctrl+S also matches while Shift is held.
    if options.save {
        if pressed(command_shift, Key::S) {
            daw_core::handlers::project::save_project(state, engine, dialogs, true);
        } else if pressed(Modifiers::COMMAND, Key::S) {
            daw_core::handlers::project::save_project(state, engine, dialogs, false);
        }
    }
    // While a text field has the keyboard, undo, redo and plain keys belong to its text.
    if text_field_focused(ctx) {
        return;
    }
    if options.history {
        if pressed(command_shift, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            daw_core::handlers::commands::step_history(state, engine, false);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            daw_core::handlers::commands::step_history(state, engine, true);
        }
    }

    // Held keys auto-repeat; these act once per press.
    let pressed_once = |modifiers, key| take_key_press(ctx, modifiers, key);
    if options.playback {
        if pressed_once(Modifiers::NONE, Key::Space) {
            commands::toggle_play(engine);
        }
        if pressed_once(Modifiers::NONE, Key::Home) | pressed_once(Modifiers::NONE, Key::Enter) {
            commands::return_to_start(state, engine);
        }
    }
    if !options.editing {
        return;
    }
    if pressed_once(Modifiers::NONE, Key::Delete) | pressed_once(Modifiers::NONE, Key::Backspace) {
        commands::delete_selection(state, engine);
    }
    // With Shift, paste and duplicate make links. (A paste arriving as a clipboard event
    // carries no modifiers of its own: Shift is read as held.)
    let shift = ctx.input(|i| i.modifiers.shift);
    let linked_duplicate = pressed_once(command_shift, Key::D);
    if linked_duplicate | pressed_once(Modifiers::COMMAND, Key::D) {
        commands::duplicate_selection(state, engine, linked_duplicate);
    }
    let linked_paste = pressed_once(command_shift, Key::V);
    if pressed_once(Modifiers::NONE, Key::M) {
        let at = state.playhead_position;
        commands::add_marker(state, engine, at);
    }
    // On the desktop these keys arrive as clipboard events, not key presses.
    let (copy, cut, paste) = take_clipboard_events(ctx);
    if copy | pressed_once(Modifiers::COMMAND, Key::C)
        && let Some(line) = commands::copy_selection(state, engine)
    {
        ctx.copy_text(line);
    }
    if cut | pressed_once(Modifiers::COMMAND, Key::X)
        && let Some(line) = commands::cut_selection(state, engine)
    {
        ctx.copy_text(line);
    }
    if linked_paste | paste | pressed_once(Modifiers::COMMAND, Key::V) {
        let at = state.playhead_position;
        commands::paste(state, engine, None, at, linked_paste || shift);
    }
}

/// Remove this frame's copy, cut and paste events (what the platform's shortcuts for them
/// become), and report which there were. Only called while no text field has the keyboard.
fn take_clipboard_events(ctx: &egui::Context) -> (bool, bool, bool) {
    ctx.input_mut(|input| {
        let (mut copy, mut cut, mut paste) = (false, false, false);
        input.events.retain(|event| match event {
            egui::Event::Copy => {
                copy = true;
                false
            }
            egui::Event::Cut => {
                cut = true;
                false
            }
            egui::Event::Paste(_) | egui::Event::PasteImage(_) => {
                paste = true;
                false
            }
            _ => true,
        });
        (copy, cut, paste)
    })
}

/// Whether the widget with keyboard focus is a text field (including a number field being
/// typed into). `Context::wants_keyboard_input` is true for any focused widget, so a button
/// reached with Tab would otherwise switch every shortcut off.
/// `?` shows the shortcut sheet, or hides it (not while "save changes?" is open, nor while a
/// text field has the keyboard).
pub(crate) fn toggle_shortcut_sheet(state: &mut DawState, ctx: &egui::Context) {
    if state.unsaved_prompt.is_none()
        && !text_field_focused(ctx)
        && take_key_press(ctx, egui::Modifiers::NONE, egui::Key::Questionmark)
    {
        state.shortcuts_open = !state.shortcuts_open;
    }
}

fn text_field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// Remove this frame's presses of `key` with `modifiers` (Shift and Alt may also be held),
/// auto-repeats included, and report whether one of them was a fresh press.
fn take_key_press(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> bool {
    ctx.input_mut(|input| {
        let mut fresh = false;
        input.events.retain(|event| match event {
            egui::Event::Key {
                key: k,
                pressed: true,
                repeat,
                modifiers: m,
                ..
            } if *k == key && m.matches_logically(modifiers) => {
                fresh |= !repeat;
                false
            }
            _ => true,
        });
        fresh
    })
}
