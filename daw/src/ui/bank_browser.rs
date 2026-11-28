use crate::handlers::banks;
use crate::ui::icons::Icon;
use crate::{AudioEngineHandle, state::DawState};
use eframe::egui;
use runtime::{BankId, CueId, LoadPriority};

/// The bank list's rename dialogs: which is open, and the name being typed.
#[derive(Default, Debug)]
pub struct BankBrowserState {
    pub show_rename_bank_dialog: Option<BankId>,
    pub show_rename_cue_dialog: Option<(BankId, CueId)>,
    pub rename_bank_name: String,
    pub rename_cue_name: String,
}

pub struct BankBrowser;

impl BankBrowser {
    pub fn show(state: &mut DawState, engine: &mut AudioEngineHandle, parent: &mut egui::Ui) {
        let ctx = &parent.ctx().clone();
        egui::Panel::left("bank_browser")
            .default_size(250.0)
            .resizable(true)
            .show(parent, |ui| {
                ui.heading("Banks");
                let mut export_bank: Option<BankId> = None;

                // Session info
                if let Some(session) = &state.session {
                    ui.label(format!("Session: {}", session.name));
                    ui.horizontal(|ui| {
                        let mut fade_ms = session.global_settings.fade_ms;
                        let label = ui.label("Fade");
                        let response = ui
                            .add(
                                egui::DragValue::new(&mut fade_ms)
                                    .range(0..=5000)
                                    .suffix(" ms"),
                            )
                            .labelled_by(label.id)
                            .on_hover_text(
                                "How long playback takes to fade out when it stops, pauses or \
                                 switches cue, and to fade in when it resumes partway through a \
                                 cue (0 cuts at once)",
                            );
                        if response.changed() {
                            crate::handlers::session::set_fade_time(engine, fade_ms);
                        }
                    });
                    let duck = session.global_settings.duck;
                    crate::ui::states_panel::ducking_section(ui, engine, duck);
                    crate::ui::states_panel::states_section(ui, engine, state);
                    ui.separator();
                }

                // Bank creation toolbar
                ui.horizontal(|ui| {
                    if ui
                        .add(Icon::NewFolder.button_with_text(ui, "New Bank"))
                        .clicked()
                    {
                        banks::create_bank(state, engine);
                    }

                    ui.separator();

                    if ui
                        .add(Icon::Import.button_with_text(ui, "Import").small())
                        .on_hover_text("Add the bank from a bank file (or all banks of a project)")
                        .clicked()
                    {
                        crate::handlers::project::import_bank(state, engine);
                    }

                    if ui
                        .add_enabled(
                            state.current_bank_id.is_some(),
                            Icon::Export.button_with_text(ui, "Export").small(),
                        )
                        .on_hover_text("Write the selected bank to a bank file")
                        .clicked()
                    {
                        export_bank = state.current_bank_id;
                    }
                });
                ui.separator();

                // Bank list. A bank or cue clicked is shown once the list is drawn.
                let mut show: Option<(BankId, Option<CueId>)> = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for bank in &state.banks {
                        let is_current = state.current_bank_id == Some(bank.id);
                        let is_loaded = bank.is_loaded;

                        ui.horizontal(|ui| {
                            // Bank status indicator
                            let status_color = if is_loaded {
                                egui::Color32::GREEN
                            } else {
                                egui::Color32::GRAY
                            };
                            // Painted, not a "●" glyph: the bundled fonts have none.
                            let (dot, dot_response) = ui
                                .allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.0, status_color);
                            dot_response.on_hover_text(if is_loaded {
                                "Audio loaded"
                            } else {
                                "Audio not loaded"
                            });

                            // Bank name - clickable to select
                            let bank_text = if is_current {
                                egui::RichText::new(&bank.name)
                                    .strong()
                                    .color(egui::Color32::WHITE)
                            } else {
                                egui::RichText::new(&bank.name)
                            };

                            let bank_response = ui.selectable_label(is_current, bank_text);
                            if bank_response.clicked() && !is_current {
                                // Its first cue, if it has any.
                                show = Some((bank.id, bank.cue_infos.first().map(|c| c.id)));
                            }

                            // Right-click context menu for bank
                            bank_response.context_menu(|ui| {
                                if ui.add(Icon::Add.button_with_text(ui, "New Cue")).clicked() {
                                    banks::create_cue(engine, bank);
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .add(Icon::Rename.button_with_text(ui, "Rename Bank"))
                                    .clicked()
                                {
                                    state.bank_browser_state.show_rename_bank_dialog =
                                        Some(bank.id);
                                    state.bank_browser_state.rename_bank_name = bank.name.clone();
                                    ui.close();
                                }
                                if ui
                                    .add(Icon::Export.button_with_text(ui, "Export Bank"))
                                    .clicked()
                                {
                                    export_bank = Some(bank.id);
                                    ui.close();
                                }
                                if ui
                                    .add(Icon::Delete.button_with_text(ui, "Delete Bank"))
                                    .clicked()
                                {
                                    banks::delete_bank(engine, bank.id);
                                    ui.close();
                                }
                            });

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Delete button
                                    if ui
                                        .add(Icon::Close.button(ui, "Delete bank").small())
                                        .on_hover_text("Delete bank")
                                        .clicked()
                                    {
                                        banks::delete_bank(engine, bank.id);
                                    }

                                    // Load/Unload button. The bank being edited needs its
                                    // audio, so it cannot be unloaded.
                                    let (icon, name) = if is_loaded {
                                        (Icon::Unload, "Unload bank")
                                    } else {
                                        (Icon::Load, "Load bank")
                                    };
                                    let hover = match (is_loaded, is_current) {
                                        (true, true) => "The bank being edited stays loaded",
                                        (true, false) => "Unload: free this bank's audio",
                                        (false, _) => "Load this bank's audio",
                                    };
                                    if ui
                                        .add_enabled(
                                            !(is_loaded && is_current),
                                            icon.button(ui, name).small(),
                                        )
                                        .on_hover_text(hover)
                                        .on_disabled_hover_text(hover)
                                        .clicked()
                                    {
                                        banks::toggle_loaded(engine, bank);
                                    }
                                },
                            );
                        });

                        // Show cues if this bank is current
                        if is_current {
                            ui.indent("cues", |ui| {
                                for cue in &bank.cue_infos {
                                    let is_current_cue = state.current_cue_id == Some(cue.id);

                                    ui.horizontal(|ui| {
                                        let cue_text = if is_current_cue {
                                            egui::RichText::new(&cue.name)
                                                .italics()
                                                .color(egui::Color32::WHITE)
                                        } else {
                                            egui::RichText::new(&cue.name)
                                        };
                                        ui.add(Icon::Music.image(ui.visuals().text_color()));

                                        let cue_response =
                                            ui.selectable_label(is_current_cue, cue_text);
                                        if cue_response.clicked() && !is_current_cue {
                                            show = Some((bank.id, Some(cue.id)));
                                        }

                                        // Right-click context menu for cue
                                        cue_response.context_menu(|ui| {
                                            // As a game changes cue: at the playing cue's
                                            // exit point, into this cue's entry.
                                            let playing = engine.is_playing()
                                                && engine.active_cue() != Some((bank.id, cue.id));
                                            if ui
                                                .add_enabled(
                                                    playing,
                                                    egui::Button::new("Change to This Cue"),
                                                )
                                                .on_disabled_hover_text("While another cue plays")
                                                .on_hover_text(
                                                    "Change cue as a game does: the playing \
                                                     cue leaves at its exit point, and this one \
                                                     enters at its entry",
                                                )
                                                .clicked()
                                            {
                                                engine.transition_to(bank.id, cue.id);
                                                ui.close();
                                            }
                                            let music = engine.is_playing();
                                            if ui
                                                .add_enabled(
                                                    music,
                                                    egui::Button::new("Play Alongside"),
                                                )
                                                .on_disabled_hover_text("While the music plays")
                                                .on_hover_text(
                                                    "Play this cue alongside the music, as a \
                                                     game plays an ambience bed",
                                                )
                                                .clicked()
                                            {
                                                engine.play_alongside(bank.id, cue.id);
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    music,
                                                    egui::Button::new("Play as Stinger"),
                                                )
                                                .on_disabled_hover_text("While the music plays")
                                                .on_hover_text(
                                                    "Play this cue once over the music, as its \
                                                     stinger settings say",
                                                )
                                                .clicked()
                                            {
                                                engine.play_stinger(bank.id, cue.id);
                                                ui.close();
                                            }
                                            if ui
                                                .add(
                                                    Icon::Rename.button_with_text(ui, "Rename Cue"),
                                                )
                                                .clicked()
                                            {
                                                state.bank_browser_state.show_rename_cue_dialog =
                                                    Some((bank.id, cue.id));
                                                state.bank_browser_state.rename_cue_name =
                                                    cue.name.clone();
                                                ui.close();
                                            }
                                            if ui
                                                .add(
                                                    Icon::Copy
                                                        .button_with_text(ui, "Duplicate Cue"),
                                                )
                                                .clicked()
                                            {
                                                banks::duplicate_cue(engine, bank.id, cue.id);
                                                ui.close();
                                            }
                                            if ui
                                                .add(
                                                    Icon::Delete.button_with_text(ui, "Delete Cue"),
                                                )
                                                .clicked()
                                            {
                                                banks::delete_cue(engine, bank.id, cue.id);
                                                ui.close();
                                            }
                                        });

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                // Delete cue button
                                                if ui
                                                    .add(
                                                        Icon::Close
                                                            .button(ui, "Delete cue")
                                                            .small(),
                                                    )
                                                    .on_hover_text("Delete cue")
                                                    .clicked()
                                                {
                                                    banks::delete_cue(engine, bank.id, cue.id);
                                                }
                                            },
                                        );
                                    });

                                    // Show cue info
                                    ui.horizontal(|ui| {
                                        ui.small(format!("Layers: {}", cue.layers.len()));
                                        ui.small(format!(
                                            "Duration: {:.2}s",
                                            cue.duration_samples as f32 / state.sample_rate as f32
                                        ));
                                    });
                                }

                                ui.separator();

                                // Add cue button
                                if ui.add(Icon::Add.button_with_text(ui, "New Cue")).clicked() {
                                    banks::create_cue(engine, bank);
                                }
                            });
                        }

                        // Bank info
                        ui.horizontal(|ui| {
                            let mut priority = bank.load_priority;
                            let label = ui.small("Load");
                            egui::ComboBox::from_id_salt(("load_priority", bank.id))
                                .selected_text(egui::RichText::new(priority.label()).small())
                                .show_ui(ui, |ui| {
                                    for option in LoadPriority::ALL {
                                        ui.selectable_value(&mut priority, option, option.label());
                                    }
                                })
                                .response
                                .labelled_by(label.id)
                                .on_hover_text(
                                    "When a game loads this bank's audio: Essential with the \
                                     export, Background straight after it, On demand when the \
                                     game asks for the bank or plays one of its cues. The \
                                     editor loads every bank.",
                                );
                            if priority != bank.load_priority {
                                banks::set_load_priority(engine, bank.id, priority);
                            }
                            ui.small(if is_loaded {
                                format!(
                                    "Audio: {:.1} MB",
                                    bank.memory_usage as f64 / (1024.0 * 1024.0)
                                )
                            } else {
                                "Unloaded".to_string()
                            });
                        });

                        ui.separator();
                    }
                });
                if let Some((bank_id, cue_id)) = show {
                    banks::show_cue(state, engine, bank_id, cue_id);
                }
                if let Some(bank_id) = export_bank {
                    crate::handlers::project::export_bank(state, bank_id);
                }

                // Status info at bottom
                if let Some(session) = &state.session {
                    ui.separator();
                    ui.small(format!("Loaded banks: {}", session.loaded_bank_ids.len()));
                    ui.small(format!(
                        "Sample rate: {} Hz",
                        session.global_settings.sample_rate
                    ));
                }
            });

        // Handle rename dialog
        if let Some(bank_id) = state.bank_browser_state.show_rename_bank_dialog {
            let mut open = true;
            let mut done = false;
            egui::Window::new("Rename Bank")
                .open(&mut open)
                .show(ctx, |ui| {
                    let name = &mut state.bank_browser_state.rename_bank_name;
                    let (confirmed, cancelled) = rename_fields(ui, name);
                    done = cancelled || (confirmed && banks::rename_bank(engine, bank_id, name));
                });
            if done || !open {
                state.bank_browser_state.show_rename_bank_dialog = None;
                state.bank_browser_state.rename_bank_name.clear();
            }
        }

        // Handle cue rename dialog
        if let Some((bank_id, cue_id)) = state.bank_browser_state.show_rename_cue_dialog {
            let mut open = true;
            let mut done = false;
            egui::Window::new("Rename Cue")
                .open(&mut open)
                .show(ctx, |ui| {
                    let name = &mut state.bank_browser_state.rename_cue_name;
                    let (confirmed, cancelled) = rename_fields(ui, name);
                    done = cancelled
                        || (confirmed && banks::rename_cue(engine, bank_id, cue_id, name));
                });
            if done || !open {
                state.bank_browser_state.show_rename_cue_dialog = None;
                state.bank_browser_state.rename_cue_name.clear();
            }
        }
    }
}

/// The name field and buttons of a rename dialog: whether the new name was confirmed (by
/// Rename, or Enter in the field), and whether the dialog was cancelled.
fn rename_fields(ui: &mut egui::Ui, name: &mut String) -> (bool, bool) {
    let mut confirmed = false;
    ui.horizontal(|ui| {
        ui.label("Name:");
        let edit = ui.text_edit_singleline(name);
        confirmed = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    let mut cancelled = false;
    ui.horizontal(|ui| {
        let named = !name.trim().is_empty();
        confirmed |= ui.add_enabled(named, egui::Button::new("Rename")).clicked();
        cancelled = ui.button("Cancel").clicked();
    });
    (confirmed, cancelled)
}
