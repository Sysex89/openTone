use crate::AudioEngineHandle;
use crate::ui::icons::Icon;
use opentone_core::dialogs::FileDialogs;
use opentone_core::handlers::{banks, project, session};
use opentone_core::state::DawState;
use opentone_runtime::{BankId, BankInfo, CueId, CueInfo, LoadPriority};

pub struct BankBrowser;

/// What a row of the bank list asks for that changes the editor's state, done once the
/// list is drawn (the list is drawn from that state).
enum Asked {
    /// Show this bank's cue (none, for an empty bank).
    Show(BankId, Option<CueId>),
    Export(BankId),
    RenameBank(BankId, String),
    RenameCue(BankId, CueId, String),
}

impl BankBrowser {
    /// Draw the Banks pane inside a left-side [`egui::Panel`].
    pub fn show(
        state: &mut DawState,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        parent: &mut egui::Ui,
    ) {
        egui::Panel::left("bank_browser")
            .default_size(250.0)
            .resizable(true)
            .show(parent, |ui| {
                Self::show_contents(state, engine, dialogs, ui);
            });
    }

    /// Draw the Banks pane into any host `Ui` (such as a dock tab or side panel).
    pub fn show_contents(
        state: &mut DawState,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        let ctx = ui.ctx().clone();
        ui.push_id("bank_browser", |ui| {
            Self::contents(state, engine, dialogs, ui);
        });
        rename_dialogs(state, engine, &ctx);
    }

    fn contents(
        state: &mut DawState,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        ui.heading("Banks");
        if state.session.is_some() {
            session_settings(ui, state, engine);
            ui.separator();
        }
        let mut asked = toolbar(ui, state, engine, dialogs);
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for bank in &state.banks {
                let is_current = state.current_bank_id == Some(bank.id);
                asked = bank_row(ui, engine, bank, is_current).or(asked.take());
                if is_current {
                    asked = cue_rows(ui, state, engine, bank).or(asked.take());
                }
                load_row(ui, engine, bank);
                ui.separator();
            }
        });
        if let Some(asked) = asked {
            do_asked(state, engine, dialogs, asked);
        }
        if let Some(session) = &state.session {
            ui.separator();
            ui.small(format!("Loaded banks: {}", session.loaded_bank_ids.len()));
            ui.small(format!(
                "Sample rate: {} Hz",
                session.global_settings.sample_rate
            ));
        }
    }
}

fn do_asked(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    file_dialogs: &dyn FileDialogs,
    asked: Asked,
) {
    let dialogs = &mut state.bank_browser_state;
    match asked {
        Asked::Show(bank_id, cue_id) => banks::show_cue(state, engine, bank_id, cue_id),
        Asked::Export(bank_id) => project::export_bank(state, bank_id, file_dialogs),
        Asked::RenameBank(bank_id, name) => {
            dialogs.show_rename_bank_dialog = Some(bank_id);
            dialogs.rename_bank_name = name;
        }
        Asked::RenameCue(bank_id, cue_id, name) => {
            dialogs.show_rename_cue_dialog = Some((bank_id, cue_id));
            dialogs.rename_cue_name = name;
        }
    }
}

/// The session's name, fade time, ducking and state groups.
fn session_settings(ui: &mut egui::Ui, state: &DawState, engine: &mut AudioEngineHandle) {
    let Some(info) = &state.session else {
        return;
    };
    ui.label(format!("Session: {}", info.name));
    ui.horizontal(|ui| {
        let mut fade_ms = info.global_settings.fade_ms;
        let label = ui.label("Fade");
        let field = egui::DragValue::new(&mut fade_ms)
            .range(0..=5000)
            .suffix(" ms");
        let response = ui.add(field).labelled_by(label.id).on_hover_text(
            "How long playback takes to fade out when it stops, pauses or switches cue, and \
             to fade in when it resumes partway through a cue (0 cuts at once)",
        );
        if response.changed() {
            session::set_fade_time(engine, fade_ms, crate::ui::drag::drag_under_way(ui));
        }
    });
    crate::ui::states_panel::buses_section(ui, engine, &info.buses);
    crate::ui::states_panel::ducking_section(ui, engine, info.global_settings.duck);
    crate::ui::states_panel::states_section(ui, engine, state);
}

/// New Bank, Import and Export.
fn toolbar(
    ui: &mut egui::Ui,
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
) -> Option<Asked> {
    let mut asked = None;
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
            project::import_bank(state, engine, dialogs);
        }
        if ui
            .add_enabled(
                state.current_bank_id.is_some(),
                Icon::Export.button_with_text(ui, "Export").small(),
            )
            .on_hover_text("Write the selected bank to a bank file")
            .clicked()
        {
            asked = state.current_bank_id.map(Asked::Export);
        }
    });
    asked
}

/// A bank's row: whether its audio is loaded, its name (click to show it, right-click for
/// its menu), and buttons to delete it and to load or unload it.
fn bank_row(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    bank: &BankInfo,
    is_current: bool,
) -> Option<Asked> {
    let mut asked = None;
    ui.horizontal(|ui| {
        // Painted, not a "●" glyph: the bundled fonts have none.
        let (dot, dot_response) =
            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        let (color, hover) = if bank.is_loaded {
            (egui::Color32::GREEN, "Audio loaded")
        } else {
            (egui::Color32::GRAY, "Audio not loaded")
        };
        ui.painter().circle_filled(dot.center(), 4.0, color);
        dot_response.on_hover_text(hover);

        let mut text = egui::RichText::new(&bank.name);
        if is_current {
            text = text.strong().color(egui::Color32::WHITE);
        }
        let response = ui.selectable_label(is_current, text);
        if response.clicked() && !is_current {
            // Its first cue, if it has any.
            asked = Some(Asked::Show(bank.id, bank.cue_infos.first().map(|c| c.id)));
        }
        response.context_menu(|ui| asked = bank_menu(ui, engine, bank).or(asked.take()));

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(Icon::Close.button(ui, "Delete bank").small())
                .on_hover_text("Delete bank")
                .clicked()
            {
                banks::delete_bank(engine, bank.id);
            }
            // The bank being edited needs its audio, so it cannot be unloaded.
            let (icon, name) = if bank.is_loaded {
                (Icon::Unload, "Unload bank")
            } else {
                (Icon::Load, "Load bank")
            };
            let hover = match (bank.is_loaded, is_current) {
                (true, true) => "The bank being edited stays loaded",
                (true, false) => "Unload: free this bank's audio",
                (false, _) => "Load this bank's audio",
            };
            let button = icon.button(ui, name).small();
            if ui
                .add_enabled(!(bank.is_loaded && is_current), button)
                .on_hover_text(hover)
                .on_disabled_hover_text(hover)
                .clicked()
            {
                banks::toggle_loaded(engine, bank);
            }
        });
    });
    asked
}

/// A bank's right-click menu.
fn bank_menu(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, bank: &BankInfo) -> Option<Asked> {
    let mut asked = None;
    if ui.add(Icon::Add.button_with_text(ui, "New Cue")).clicked() {
        banks::create_cue(engine, bank);
        ui.close();
    }
    ui.separator();
    if ui
        .add(Icon::Rename.button_with_text(ui, "Rename Bank"))
        .clicked()
    {
        asked = Some(Asked::RenameBank(bank.id, bank.name.clone()));
        ui.close();
    }
    if ui
        .add(Icon::Export.button_with_text(ui, "Export Bank"))
        .clicked()
    {
        asked = Some(Asked::Export(bank.id));
        ui.close();
    }
    if ui
        .add(Icon::Delete.button_with_text(ui, "Delete Bank"))
        .clicked()
    {
        banks::delete_bank(engine, bank.id);
        ui.close();
    }
    asked
}

/// The cues of the bank on show: each to show, with its menu and a delete button and its
/// size, and a button for a new one.
fn cue_rows(
    ui: &mut egui::Ui,
    state: &DawState,
    engine: &mut AudioEngineHandle,
    bank: &BankInfo,
) -> Option<Asked> {
    let mut asked = None;
    ui.indent("cues", |ui| {
        for cue in &bank.cue_infos {
            let is_current = state.current_cue_id == Some(cue.id);
            ui.horizontal(|ui| {
                ui.add(Icon::Music.image(ui.visuals().text_color()));
                let mut text = egui::RichText::new(&cue.name);
                if is_current {
                    text = text.italics().color(egui::Color32::WHITE);
                }
                let response = ui.selectable_label(is_current, text);
                if response.clicked() && !is_current {
                    asked = Some(Asked::Show(bank.id, Some(cue.id)));
                }
                response.context_menu(|ui| {
                    asked = cue_menu(ui, engine, bank.id, cue).or(asked.take());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(Icon::Close.button(ui, "Delete cue").small())
                        .on_hover_text("Delete cue")
                        .clicked()
                    {
                        banks::delete_cue(engine, bank.id, cue.id);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.small(format!("Layers: {}", cue.layers.len()));
                let seconds = cue.duration_samples as f32 / state.sample_rate as f32;
                ui.small(format!("Duration: {seconds:.2}s"));
            });
        }
        ui.separator();
        if ui.add(Icon::Add.button_with_text(ui, "New Cue")).clicked() {
            banks::create_cue(engine, bank);
        }
    });
    asked
}

/// A cue's right-click menu: try it as a game would (change to it, play it alongside or as
/// a stinger), rename, duplicate or delete it.
fn cue_menu(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    bank_id: BankId,
    cue: &CueInfo,
) -> Option<Asked> {
    let music = engine.is_playing();
    // As a game changes cue: at the playing cue's exit point, into this cue's entry.
    let another_plays = music && engine.active_cue() != Some((bank_id, cue.id));
    if ui
        .add_enabled(another_plays, egui::Button::new("Change to This Cue"))
        .on_disabled_hover_text("While another cue plays")
        .on_hover_text(
            "Change cue as a game does: the playing cue leaves at its exit point, and this \
             one enters at its entry",
        )
        .clicked()
    {
        engine.transition_to(bank_id, cue.id);
        ui.close();
    }
    if ui
        .add_enabled(music, egui::Button::new("Play Alongside"))
        .on_disabled_hover_text("While the music plays")
        .on_hover_text("Play this cue alongside the music, as a game plays an ambience bed")
        .clicked()
    {
        engine.play_alongside(bank_id, cue.id);
        ui.close();
    }
    if ui
        .add_enabled(music, egui::Button::new("Play as Stinger"))
        .on_disabled_hover_text("While the music plays")
        .on_hover_text("Play this cue once over the music, as its stinger settings say")
        .clicked()
    {
        engine.play_stinger(bank_id, cue.id);
        ui.close();
    }
    let mut asked = None;
    if ui
        .add(Icon::Rename.button_with_text(ui, "Rename Cue"))
        .clicked()
    {
        asked = Some(Asked::RenameCue(bank_id, cue.id, cue.name.clone()));
        ui.close();
    }
    if ui
        .add(Icon::Copy.button_with_text(ui, "Duplicate Cue"))
        .clicked()
    {
        banks::duplicate_cue(engine, bank_id, cue.id);
        ui.close();
    }
    if ui
        .add(Icon::Delete.button_with_text(ui, "Delete Cue"))
        .clicked()
    {
        banks::delete_cue(engine, bank_id, cue.id);
        ui.close();
    }
    asked
}

/// When a game loads the bank's audio, and how much it takes.
fn load_row(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, bank: &BankInfo) {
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
                "When a game loads this bank's audio: Essential with the export, Background \
                 straight after it, On demand when the game asks for the bank or plays one of \
                 its cues. The editor loads every bank.",
            );
        if priority != bank.load_priority {
            banks::set_load_priority(engine, bank.id, priority);
        }
        ui.small(if bank.is_loaded {
            format!(
                "Audio: {:.1} MB",
                bank.memory_usage as f64 / (1024.0 * 1024.0)
            )
        } else {
            "Unloaded".to_string()
        });
    });
}

/// The rename dialogs, while one is open.
fn rename_dialogs(state: &mut DawState, engine: &mut AudioEngineHandle, ctx: &egui::Context) {
    if let Some(bank_id) = state.bank_browser_state.show_rename_bank_dialog {
        let dialogs = &mut state.bank_browser_state;
        let (done, note) =
            rename_dialog(ctx, "Rename Bank", &mut dialogs.rename_bank_name, |name| {
                banks::rename_bank(engine, bank_id, name)
            });
        if done {
            dialogs.show_rename_bank_dialog = None;
            dialogs.rename_bank_name.clear();
        }
        state.status_message = note.or(state.status_message.take());
    }
    if let Some((bank_id, cue_id)) = state.bank_browser_state.show_rename_cue_dialog {
        let dialogs = &mut state.bank_browser_state;
        let (done, note) = rename_dialog(ctx, "Rename Cue", &mut dialogs.rename_cue_name, |name| {
            banks::rename_cue(engine, bank_id, cue_id, name)
        });
        if done {
            dialogs.show_rename_cue_dialog = None;
            dialogs.rename_cue_name.clear();
        }
        state.status_message = note.or(state.status_message.take());
    }
}

/// A rename dialog titled `title` over `name`; `rename` makes the rename and returns the
/// name it got (none if refused). Returns whether the dialog is done (renamed, cancelled or
/// closed), and what the status bar says if the name was numbered for being taken.
fn rename_dialog(
    ctx: &egui::Context,
    title: &str,
    name: &mut String,
    rename: impl FnOnce(&str) -> Option<String>,
) -> (bool, Option<String>) {
    let mut open = true;
    let (mut done, mut note) = (false, None);
    egui::Window::new(title).open(&mut open).show(ctx, |ui| {
        let (confirmed, cancelled) = rename_fields(ui, name);
        let got = if confirmed { rename(name) } else { None };
        note = got
            .as_deref()
            .and_then(|got| banks::numbered_note(name, got));
        done = cancelled || got.is_some();
    });
    (done || !open, note)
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
