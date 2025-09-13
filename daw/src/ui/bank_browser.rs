use eframe::egui;
use runtime::{BankId, CueId, LoadPriority};
use crate::{state::DawState, AudioEngineHandle};

pub struct BankBrowser;

impl BankBrowser {
    pub fn show(state: &mut DawState, engine: &mut AudioEngineHandle, ctx: &egui::Context) {
        egui::SidePanel::left("bank_browser")
            .default_width(250.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.heading("Banks");

                // Session info
                if let Some(session) = &state.session {
                    ui.label(format!("Session: {}", session.name));
                    ui.separator();
                }

                // Bank creation
                ui.horizontal(|ui| {
                    if ui.button("+ Bank").clicked() {
                        engine.send(runtime::EngineMessage::CreateBank {
                            name: format!("Bank {}", state.banks.len() + 1),
                            load_priority: LoadPriority::OnDemand,
                        });
                    }
                });
                ui.separator();

                // Bank list
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for bank in &state.banks {
                        let is_current = state.current_bank_id == Some(bank.id);
                        let is_loaded = bank.is_loaded;

                        ui.horizontal(|ui| {
                            // Bank status indicator
                            let status_color = if is_loaded { egui::Color32::GREEN } else { egui::Color32::RED };
                            ui.colored_label(status_color, "●");

                            // Bank name - clickable to select
                            let bank_text = if is_current {
                                egui::RichText::new(&bank.name).strong()
                            } else {
                                egui::RichText::new(&bank.name)
                            };

                            if ui.selectable_label(false, bank_text).clicked() {
                                state.current_bank_id = Some(bank.id);
                                // Select first cue if available
                                if let Some(first_cue) = bank.cue_infos.first() {
                                    state.current_cue_id = Some(first_cue.id);
                                }
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                // Load/Unload button
                                let button_text = if is_loaded { "Unload" } else { "Load" };
                                if ui.small_button(button_text).clicked() {
                                    let message = if is_loaded {
                                        runtime::EngineMessage::UnloadBank(bank.id)
                                    } else {
                                        runtime::EngineMessage::LoadBank(bank.id)
                                    };
                                    engine.send(message);
                                }
                            });
                        });

                        // Show cues if this bank is current
                        if is_current {
                            ui.indent("cues", |ui| {
                                for cue in &bank.cue_infos {
                                    let is_current_cue = state.current_cue_id == Some(cue.id);
                                    let cue_text = if is_current_cue {
                                        egui::RichText::new(&cue.name).italics()
                                    } else {
                                        egui::RichText::new(&cue.name)
                                    };

                                    if ui.selectable_label(is_current_cue, cue_text).clicked() {
                                        state.current_cue_id = Some(cue.id);
                                        engine.send(runtime::EngineMessage::SelectCue {
                                            bank_id: bank.id,
                                            cue_id: cue.id,
                                        });
                                    }
                                }

                                // Add cue button
                                if ui.small_button("+ Cue").clicked() {
                                    engine.send(runtime::EngineMessage::CreateCue {
                                        bank_id: bank.id,
                                        name: format!("Cue {}", bank.cue_infos.len() + 1),
                                    });
                                }
                            });
                        }

                        // Bank info
                        ui.horizontal(|ui| {
                            ui.small(format!("Priority: {:?}", bank.load_priority));
                            if let Some(budget) = bank.memory_budget {
                                ui.small(format!("Budget: {}MB", budget / 1024 / 1024));
                            }
                        });

                        ui.separator();
                    }
                });

                // Status info at bottom
                if let Some(session) = &state.session {
                    ui.separator();
                    ui.small(format!("Loaded banks: {}", session.loaded_bank_ids.len()));
                    ui.small(format!("Sample rate: {} Hz", session.global_settings.sample_rate));
                }
            });
    }
}