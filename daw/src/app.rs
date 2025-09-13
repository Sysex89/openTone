use eframe::egui;
use crate::{
    AudioEngineHandle, 
    handlers::engine_events::handle_engine_events, 
    state::DawState, 
    ui::{
        asset_browser::AssetBrowser,
        bank_browser::BankBrowser,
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
}

impl DawApp {
    pub fn new(engine_handle: AudioEngineHandle) -> Self {
        let sample_rate = engine_handle.sample_rate;
        Self {
            engine_handle,
            state: DawState::new(sample_rate),
        }
    }
}

impl eframe::App for DawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Handle events from the audio engine
        handle_engine_events(&mut self.state, &mut self.engine_handle);

        // Show UI components
        StatusPanel::show(&self.state, ctx);
        BankBrowser::show(&mut self.state, &mut self.engine_handle, ctx);
        AssetBrowser::show(&mut self.state, ctx);
        ContextMenu::show(&mut self.state, &mut self.engine_handle, ctx);

        // Main content area
        egui::CentralPanel::default().show(ctx, |ui| {
            // Transport controls
            TransportControls::show(&mut self.state, &mut self.engine_handle, ui);
            ui.separator();

            // Main timeline
            Timeline::show(&mut self.state, &mut self.engine_handle, ui);
        });

        // Request repaint to keep playhead updated
        ctx.request_repaint();
    }
}