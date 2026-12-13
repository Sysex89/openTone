//! The timeline's right-click menu. Its entries depend on what was clicked: empty space on a
//! track, an element, a clip, or the time ruler.

use crate::ui::geometry::{ToCore, ToEgui};
use crate::ui::icons::Icon;
use crate::{AudioEngineHandle, ElementType};
use opentone_core::dialogs::FileDialogs;
use opentone_core::handlers::commands::{self, LoopEnd};
use opentone_core::handlers::{clip_edit, cue_edits::CueEdits};
use opentone_core::state::{ContextMenuState, DawState, MenuTarget};

pub struct ContextMenu;

impl ContextMenu {
    /// Open the menu for `target` at `position` (replacing any open one).
    pub fn open(state: &mut DawState, position: egui::Pos2, target: MenuTarget) {
        state.interaction.context_menu = Some(ContextMenuState {
            position: position.to_core(),
            target,
        });
    }

    pub fn show(
        state: &mut DawState,
        engine: &mut AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ctx: &egui::Context,
    ) {
        let Some(menu) = state.interaction.context_menu.clone() else {
            return;
        };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.interaction.context_menu = None;
            return;
        }
        let mut close = false;
        let response = egui::Area::new(egui::Id::unique("context_menu"))
            .fixed_pos(menu.position.to_egui())
            .order(egui::Order::Foreground)
            .interactable(true)
            .movable(false)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_min_width(170.0);
                    close = match menu.target {
                        MenuTarget::Track { layer_id, time } => {
                            track_menu(state, engine, ui, layer_id, time)
                        }
                        MenuTarget::Element { element_id } => {
                            element_menu(state, engine, ui, element_id)
                        }
                        MenuTarget::Clip { clip_id } => {
                            clip_menu(state, engine, dialogs, ui, clip_id)
                        }
                        MenuTarget::Ruler { time } => ruler_menu(state, engine, ui, time),
                        MenuTarget::Marker { marker_id } => {
                            mark_menu(state, engine, ui, "Delete Marker", |edits| {
                                edits.delete_marker(marker_id)
                            })
                        }
                        MenuTarget::Tempo { tempo_id } => {
                            mark_menu(state, engine, ui, "Delete Tempo Marker", |edits| {
                                edits.delete_tempo_marker(tempo_id)
                            })
                        }
                        MenuTarget::Jump { jump_id } => {
                            mark_menu(state, engine, ui, "Delete Jump Region", |edits| {
                                edits.delete_jump(jump_id)
                            })
                        }
                    };
                });
            });
        // A click elsewhere closes it (a right-click elsewhere opens another).
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_click()
                && !i.pointer.secondary_clicked()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !response.response.rect.contains(p))
        });
        if close || clicked_outside {
            state.interaction.context_menu = None;
        }
    }
}

/// Empty space on a track. Returns true once an entry has been chosen.
fn track_menu(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
    layer_id: u64,
    time: u64,
) -> bool {
    let Some((index, count, elements)) = state.current_cue().and_then(|cue| {
        let index = cue.layers.iter().position(|l| l.id == layer_id)?;
        Some((index, cue.layers.len(), cue.layers[index].elements.len()))
    }) else {
        return true; // the track is gone
    };
    if ui.button("Add Empty Element Here").clicked() {
        commands::add_empty_element(state, engine, layer_id, time);
        return true;
    }
    if ui.button("Move Playhead Here").clicked() {
        commands::move_playhead(state, engine, time);
        return true;
    }
    let paste_keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND,
        egui::Key::V,
    ));
    let paste = ui
        .add_enabled(
            !state.clipboard.is_empty(),
            egui::Button::new("Paste Here").shortcut_text(paste_keys),
        )
        .on_hover_text("The copied elements, the earliest here, or later if others are in the way")
        .on_disabled_hover_text("Copy or cut elements first");
    if paste.clicked() {
        let at = state.snapper().snap(time as i64) as u64;
        commands::paste(state, engine, Some(index), at, false);
        return true;
    }
    let linked_keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::V,
    ));
    let paste_linked = ui
        .add_enabled(
            !state.clipboard.is_empty(),
            egui::Button::new("Paste Linked Here").shortcut_text(linked_keys),
        )
        .on_hover_text(
            "Links of the copied elements: they share their clips and settings, \
             each keeping its own place",
        )
        .on_disabled_hover_text("Copy elements first");
    if paste_linked.clicked() {
        let at = state.snapper().snap(time as i64) as u64;
        commands::paste(state, engine, Some(index), at, true);
        return true;
    }
    ui.separator();
    if ui
        .add_enabled(index > 0, egui::Button::new("Move Track Up"))
        .clicked()
    {
        commands::move_track(state, engine, layer_id, index - 1);
        return true;
    }
    if ui
        .add_enabled(index + 1 < count, egui::Button::new("Move Track Down"))
        .clicked()
    {
        commands::move_track(state, engine, layer_id, index + 1);
        return true;
    }
    let delete = ui.button("Delete Track");
    let delete = match elements {
        0 => delete,
        n => delete.on_hover_text(format!("Deletes its {n} element(s) too")),
    };
    if delete.clicked() {
        commands::delete_track(state, engine, layer_id);
        return true;
    }
    false
}

/// An element and the selection it belongs to (made so when the menu opened).
fn element_menu(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
    element_id: u64,
) -> bool {
    let Some(current_type) = state
        .current_cue()
        .into_iter()
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .find(|e| e.id == element_id)
        .map(|e| e.element_type)
    else {
        return true; // the element is gone
    };
    let selected = commands::selected_elements(state);
    let several = selected.len() > 1;
    let mut chosen = false;
    let type_label = if several {
        format!("Type ({} elements)", selected.len())
    } else {
        format!("Type: {}", current_type.name())
    };
    ui.menu_button(type_label, |ui| {
        for element_type in ElementType::all() {
            if ui
                .selectable_label(current_type == *element_type, element_type.name())
                .clicked()
            {
                commands::set_selection_type(state, engine, *element_type);
                chosen = true;
            }
        }
    });
    if chosen {
        return true;
    }
    ui.separator();
    let duplicate_shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND,
        egui::Key::D,
    ));
    let duplicate = egui::Button::new(if several {
        "Duplicate Elements"
    } else {
        "Duplicate Element"
    })
    .shortcut_text(duplicate_shortcut);
    if ui.add(duplicate).clicked() {
        commands::duplicate_selection(state, engine, false);
        return true;
    }
    let linked_keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::D,
    ));
    if ui
        .add(egui::Button::new("Duplicate Linked").shortcut_text(linked_keys))
        .on_hover_text("Copies sharing their clips and settings with the originals")
        .clicked()
    {
        commands::duplicate_selection(state, engine, true);
        return true;
    }
    let shortcut = |key| {
        ui.ctx()
            .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key))
    };
    let (copy_keys, cut_keys) = (shortcut(egui::Key::C), shortcut(egui::Key::X));
    if ui
        .add(egui::Button::new("Copy").shortcut_text(copy_keys))
        .clicked()
    {
        if let Some(line) = commands::copy_selection(state, engine) {
            ui.ctx().copy_text(line);
        }
        return true;
    }
    if ui
        .add(egui::Button::new("Cut").shortcut_text(cut_keys))
        .clicked()
    {
        if let Some(line) = commands::cut_selection(state, engine) {
            ui.ctx().copy_text(line);
        }
        return true;
    }
    if ui.button("Set Loop to Selection").clicked() {
        commands::loop_selection(state, engine);
        return true;
    }
    let delete = egui::Button::new(if several {
        "Delete Elements"
    } else {
        "Delete Element"
    })
    .shortcut_text("Del");
    if ui.add(delete).clicked() {
        commands::delete_selection(state, engine);
        return true;
    }
    let can_quantize = state.snap_enabled
        && (state.snap_interval_samples > 0 || state.snap_to != opentone_core::state::SnapTo::Grid);
    if ui
        .add_enabled(can_quantize, egui::Button::new("Quantize to Grid"))
        .on_disabled_hover_text("Turn Snap on to quantize")
        .clicked()
    {
        commands::quantize_selection(state, engine);
        return true;
    }
    false
}

/// A clip (selected when the menu opened).
fn clip_menu(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn FileDialogs,
    ui: &mut egui::Ui,
    clip_id: u64,
) -> bool {
    let Some((element_id, gain_db)) = state
        .current_cue()
        .into_iter()
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .find_map(|e| {
            let clip = e.clips.iter().find(|c| c.id == clip_id)?;
            Some((e.id, clip.gain_db))
        })
    else {
        return true; // the clip is gone
    };
    if let Some(path) = state
        .current_cue()
        .into_iter()
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .flat_map(|e| e.clips.iter())
        .find(|c| c.id == clip_id)
        .map(|c| c.asset_id.clone())
        .filter(|path| commands::is_missing(state, path))
    {
        if ui
            .button("Locate File…")
            .on_hover_text(format!("{path} is missing"))
            .clicked()
        {
            commands::locate_missing(state, engine, dialogs, &path);
            return true;
        }
        ui.separator();
    }
    if ui
        .add(egui::Button::new("Delete Clip").shortcut_text("Del"))
        .clicked()
    {
        // This clip, whatever else was selected since the menu opened.
        opentone_core::handlers::selection::SelectionHandler::select_clip(state, clip_id);
        commands::delete_selection(state, engine);
        return true;
    }
    if ui
        .add_enabled(gain_db != 0.0, egui::Button::new("Reset Gain to 0 dB"))
        .clicked()
    {
        clip_edit::set_gain(engine, clip_id, 0.0, false);
        return true;
    }
    let silent = gain_db == f32::NEG_INFINITY;
    if ui
        .button(if silent { "Unsilence" } else { "Silence" })
        .clicked()
    {
        let gain_db = if silent { 0.0 } else { f32::NEG_INFINITY };
        clip_edit::set_gain(engine, clip_id, gain_db, false);
        return true;
    }
    ui.separator();
    if ui.button("Select Its Element").clicked() {
        opentone_core::handlers::selection::SelectionHandler::select_element_with_modifiers(
            state, element_id, false,
        );
        return true;
    }
    false
}

/// The time ruler.
fn ruler_menu(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
    time: u64,
) -> bool {
    if ui.button("Move Playhead Here").clicked() {
        commands::move_playhead(state, engine, time);
        return true;
    }
    ui.separator();
    if ui.button("Set Loop Start Here").clicked() {
        commands::set_loop_end(state, engine, LoopEnd::Start, time);
        return true;
    }
    if ui.button("Set Loop End Here").clicked() {
        commands::set_loop_end(state, engine, LoopEnd::End, time);
        return true;
    }
    ui.separator();
    if ui.button("Add Marker Here").clicked() {
        commands::add_marker(state, engine, time);
        return true;
    }
    if ui.button("Add Jump Region Here").clicked() {
        commands::add_jump(state, engine, time);
        return true;
    }
    if ui
        .button("Add Tempo Marker Here")
        .on_hover_text(
            "From here on, beats and bars at a tempo and metre: for snapping, for changes of \
             cue on the next beat or bar, and for beat events to the game",
        )
        .clicked()
    {
        commands::add_tempo_marker(state, engine, time);
        return true;
    }
    false
}

/// A marker or jump region: one entry, removing it.
fn mark_menu(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
    label: &str,
    delete: impl FnOnce(&mut CueEdits),
) -> bool {
    if ui.add(Icon::Delete.button_with_text(ui, label)).clicked() {
        if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
            delete(&mut CueEdits::new(engine, bank_id, cue_id));
        }
        state.clear_selection();
        return true;
    }
    false
}
