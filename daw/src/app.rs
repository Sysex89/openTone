use crate::{
    AudioEngineHandle,
    handlers::engine_events::handle_engine_events,
    state::DawState,
    ui::{
        asset_browser::AssetBrowser, bank_browser::BankBrowser, context_menu::ContextMenu,
        inspector::Inspector, layer_mixer::LayerMixer, status_panel::StatusPanel,
        timeline::Timeline, transport_controls::TransportControls,
    },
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
        let state = DawState::new(sample_rate);

        // Apply Windows 95 style visuals once at startup
        apply_windows95_style(&cc.egui_ctx, &state.theme);

        Self {
            engine_handle,
            state,
        }
    }
}

impl eframe::App for DawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        draw_ui(&mut self.state, &mut self.engine_handle, ctx);

        // Request repaint to keep playhead updated
        ctx.request_repaint();
    }
}

/// One frame of the editor: take in engine events, handle shortcuts, draw every panel.
pub fn draw_ui(state: &mut DawState, engine_handle: &mut AudioEngineHandle, ctx: &egui::Context) {
    // Handle events from the audio engine
    handle_engine_events(state, engine_handle);
    handle_shortcuts(state, engine_handle, ctx);

    // Show UI components
    StatusPanel::show(state, engine_handle, ctx);
    BankBrowser::show(state, engine_handle, ctx);
    AssetBrowser::show(state, ctx);
    Inspector::show(state, engine_handle, ctx);
    ContextMenu::show(state, engine_handle, ctx);

    // Main content area
    egui::CentralPanel::default().show(ctx, |ui| {
        // Transport controls
        TransportControls::show(state, engine_handle, ui);
        LayerMixer::show(state, engine_handle, ui);
        ui.separator();

        // Main timeline
        Timeline::show(state, engine_handle, ui);
    });
}

/// Keyboard shortcuts: Ctrl+S save, Ctrl+Shift+S save as, Ctrl+Z undo, Ctrl+Shift+Z or
/// Ctrl+Y redo (Cmd on macOS).
fn handle_shortcuts(state: &mut DawState, engine: &mut AudioEngineHandle, ctx: &egui::Context) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let pressed = |modifiers, key| {
        ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
    };
    // The more specific shortcut first: Ctrl+S also matches while Shift is held.
    if pressed(command_shift, Key::S) {
        crate::ui::status_panel::save_project(state, engine, true);
    } else if pressed(Modifiers::COMMAND, Key::S) {
        crate::ui::status_panel::save_project(state, engine, false);
    }
    // While a text field has the keyboard, undo and redo belong to its text.
    if ctx.wants_keyboard_input() {
        return;
    }
    if pressed(command_shift, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
        engine.send(runtime::EngineMessage::Redo);
    } else if pressed(Modifiers::COMMAND, Key::Z) {
        engine.send(runtime::EngineMessage::Undo);
    }
}

/// Apply a Windows95 inspired egui style (three-tone greys, inset/outset look)
fn apply_windows95_style(ctx: &egui::Context, theme: &crate::config::Theme) {
    use egui::{Stroke, Visuals, style::Selection};
    let mut style = (*ctx.style()).clone();

    // Base greys
    let light = egui::Color32::from_rgb(240, 240, 240); // button highlight
    let mid = egui::Color32::from_rgb(214, 211, 206); // face
    let dark = egui::Color32::from_rgb(128, 128, 128); // shadow
    let darker = egui::Color32::from_rgb(64, 64, 64); // deep shadow

    let mut visuals = Visuals::light();
    visuals.override_text_color = Some(egui::Color32::BLACK);
    visuals.panel_fill = mid; // background panels
    visuals.window_fill = mid;
    visuals.widgets.noninteractive.bg_fill = mid;
    visuals.widgets.inactive.bg_fill = mid;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(222, 219, 214);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(200, 197, 192);
    visuals.widgets.open.bg_fill = visuals.widgets.active.bg_fill;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, egui::Color32::BLACK);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, egui::Color32::BLACK);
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
    ctx.set_style(style);
}
