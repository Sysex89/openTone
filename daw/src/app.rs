use eframe::egui;
use crate::{
    AudioEngineHandle, 
    handlers::engine_events::handle_engine_events, 
    state::DawState, 
    ui::{
        asset_browser::AssetBrowser,
        bank_browser::BankBrowser,
        layer_mixer::LayerMixer,
        context_menu::ContextMenu,
        status_panel::StatusPanel,
        timeline::Timeline,
        transport_controls::TransportControls
    }
};

/// Main DAW application
pub struct DawApp {
    engine_handle: AudioEngineHandle,
    state: DawState,
    applied_windows95_style: bool,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine_handle: AudioEngineHandle) -> Self {
        let sample_rate = engine_handle.sample_rate;
        let state = DawState::new(sample_rate);

        // Apply Windows 95 style visuals once at startup
        apply_windows95_style(&cc.egui_ctx, &state.theme);

        Self { engine_handle, state, applied_windows95_style: true }
    }
}

impl eframe::App for DawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Handle events from the audio engine
        handle_engine_events(&mut self.state, &mut self.engine_handle);

        // Show UI components
    StatusPanel::show(&mut self.state, &mut self.engine_handle, ctx);
        BankBrowser::show(&mut self.state, &mut self.engine_handle, ctx);
        AssetBrowser::show(&mut self.state, ctx);
        ContextMenu::show(&mut self.state, &mut self.engine_handle, ctx);

        // Main content area
        egui::CentralPanel::default().show(ctx, |ui| {
            // Transport controls
            TransportControls::show(&mut self.state, &mut self.engine_handle, ui);
            LayerMixer::show(&mut self.state, &mut self.engine_handle, ui);
            ui.separator();

            // Main timeline
            Timeline::show(&mut self.state, &mut self.engine_handle, ui);
        });

        // Request repaint to keep playhead updated
        ctx.request_repaint();
    }
}

/// Apply a Windows95 inspired egui style (three-tone greys, inset/outset look)
fn apply_windows95_style(ctx: &egui::Context, theme: &crate::config::Theme) {
    use egui::{Visuals, Stroke, style::Selection};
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