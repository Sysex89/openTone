use crate::dialogs::SystemDialogs;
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
use eframe::egui;

/// Main DAW application
pub struct DawApp {
    engine_handle: AudioEngineHandle,
    state: DawState,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine_handle: AudioEngineHandle) -> Self {
        let sample_rate = engine_handle.sample_rate;
        let mut state = DawState::new(sample_rate);
        state.recent = daw_core::recent::RecentProjects::default_file()
            .map(daw_core::recent::RecentProjects::load);
        daw_core::handlers::project::reopen_last_project(&mut state, &engine_handle);

        // Apply Windows 95 style visuals once at startup
        apply_windows95_style(&cc.egui_ctx, crate::ui::theme::theme());

        Self {
            engine_handle,
            state,
        }
    }
}

impl eframe::App for DawApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        draw_ui(&mut self.state, &mut self.engine_handle, &SystemDialogs, ui);

        // Request repaint to keep playhead updated
        ui.ctx().request_repaint();
    }
}

/// One frame of the editor in the window's root `ui`: take in engine events, handle
/// shortcuts, draw every panel. File dialogs are asked of `dialogs`.
pub fn draw_ui(
    state: &mut DawState,
    engine_handle: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ui: &mut egui::Ui,
) {
    let ctx = &ui.ctx().clone();
    crate::ui::icons::install(ctx);
    // Handle events from the audio engine
    handle_engine_events(state, engine_handle);
    unsaved_prompt::intercept_close(state, engine_handle, ctx);
    AssetBrowser::accept_dropped_files(state, engine_handle, ctx);
    update_waveforms(state, engine_handle);
    update_activity(state, engine_handle);
    update_window_title(state, engine_handle, ctx);
    // While "save changes?" is open, keys belong to it; while the shortcut list is, only `?`
    // and Escape (to close it) do anything.
    if state.unsaved_prompt.is_none()
        && !text_field_focused(ctx)
        && take_key_press(ctx, egui::Modifiers::NONE, egui::Key::Questionmark)
    {
        state.shortcuts_open = !state.shortcuts_open;
    }
    if state.unsaved_prompt.is_none() && !state.shortcuts_open {
        handle_shortcuts(state, engine_handle, dialogs, ctx);
    }

    // Show UI components
    StatusPanel::show(state, engine_handle, dialogs, ui);
    crate::ui::game_panel::show(state, ui);
    BankBrowser::show(state, engine_handle, dialogs, ui);
    AssetBrowser::show(state, engine_handle, dialogs, ui);
    Inspector::show(state, engine_handle, ui);
    ContextMenu::show(state, engine_handle, dialogs, ctx);
    unsaved_prompt::show(state, engine_handle, dialogs, ctx);
    crate::ui::shortcuts::show(state, ctx);

    // Main content area
    egui::CentralPanel::default().show(ui, |ui| {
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

/// "song.rgxproj* - Regxis": the project file, marked while it has unsaved changes.
fn update_window_title(state: &mut DawState, engine: &AudioEngineHandle, ctx: &egui::Context) {
    let modified = daw_core::handlers::project::is_modified(state, engine);
    let title = format!(
        "{}{} - Regxis",
        daw_core::handlers::project::project_name(state),
        if modified { "*" } else { "" }
    );
    if title != state.window_title {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
        state.window_title = title;
    }
}

/// Keyboard shortcuts (Cmd for Ctrl on macOS): Ctrl+S save, Ctrl+Shift+S save as, Ctrl+Z
/// undo, Ctrl+Shift+Z or Ctrl+Y redo, Space play/pause, Home or Enter return to start,
/// Delete or Backspace delete the selection, Ctrl+D duplicate it (Ctrl+Shift+D as links),
/// Ctrl+C / Ctrl+X copy or cut it, Ctrl+V paste at the playhead (Ctrl+Shift+V as links),
/// M add a marker at the playhead. The shortcut sheet (`ui::shortcuts`) lists them too.
///
/// Runs before any panel is drawn, so the keys it takes never reach a focused button (which
/// would otherwise click on Space or Enter as well).
fn handle_shortcuts(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ctx: &egui::Context,
) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let pressed = |modifiers, key| {
        ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
    };
    // The more specific shortcut first: Ctrl+S also matches while Shift is held.
    if pressed(command_shift, Key::S) {
        daw_core::handlers::project::save_project(state, engine, dialogs, true);
    } else if pressed(Modifiers::COMMAND, Key::S) {
        daw_core::handlers::project::save_project(state, engine, dialogs, false);
    }
    // While a text field has the keyboard, undo, redo and plain keys belong to its text.
    if text_field_focused(ctx) {
        return;
    }
    if pressed(command_shift, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
        daw_core::handlers::commands::step_history(state, engine, false);
    } else if pressed(Modifiers::COMMAND, Key::Z) {
        daw_core::handlers::commands::step_history(state, engine, true);
    }

    // Held keys auto-repeat; these act once per press.
    let pressed_once = |modifiers, key| take_key_press(ctx, modifiers, key);
    if pressed_once(Modifiers::NONE, Key::Space) {
        commands::toggle_play(engine);
    }
    if pressed_once(Modifiers::NONE, Key::Home) | pressed_once(Modifiers::NONE, Key::Enter) {
        commands::return_to_start(state, engine);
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

/// Apply a Windows95 inspired egui style (three-tone greys, inset/outset look)
fn apply_windows95_style(ctx: &egui::Context, theme: &crate::ui::theme::Theme) {
    use egui::{Stroke, Visuals, style::Selection};
    let mut style = (*ctx.global_style()).clone();

    // Base greys
    let light = egui::Color32::from_rgb(240, 240, 240); // button highlight
    let mid = egui::Color32::from_rgb(214, 211, 206); // face
    let dark = egui::Color32::from_rgb(128, 128, 128); // shadow
    let darker = egui::Color32::from_rgb(64, 64, 64); // deep shadow

    let mut visuals = Visuals::light();
    visuals.panel_fill = mid; // background panels
    visuals.window_fill = mid;
    visuals.widgets.noninteractive.bg_fill = mid;
    visuals.widgets.inactive.bg_fill = mid;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(222, 219, 214);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(200, 197, 192);
    visuals.widgets.open.bg_fill = visuals.widgets.active.bg_fill;
    // Black text in every state. Not through `override_text_color`: that would also win over
    // `selection.stroke`, leaving selected (navy) toggles and labels with black text.
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.fg_stroke = Stroke::new(1.0_f32, egui::Color32::BLACK);
    }
    visuals.window_stroke = Stroke::new(1.0_f32, dark);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, dark);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, darker);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, darker);
    visuals.selection = Selection {
        bg_fill: theme.clip_bg_selected, // navy-ish
        stroke: Stroke::new(1.0_f32, light),
    };
    visuals.extreme_bg_color = light; // used for sunken panels
    visuals.code_bg_color = egui::Color32::from_rgb(235, 235, 235);
    // Current egui version removed direct rounding fields or changed them; rely on square defaults.

    style.visuals = visuals;
    style.spacing.button_padding = egui::vec2(6.0, 2.0);
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    // Adjust window margins (convert to i8 bounds if needed by API). Here we just tweak existing margins.
    // window_margin fields are i8 in this egui version
    style.spacing.window_margin.left = 6;
    style.spacing.window_margin.right = 6;
    style.spacing.window_margin.top = 6;
    style.spacing.window_margin.bottom = 6;
    style.visuals.indent_has_left_vline = false; // cleaner retro look
    // The same look whichever theme the system asks for.
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_style_of(egui::Theme::Dark, style);
}
