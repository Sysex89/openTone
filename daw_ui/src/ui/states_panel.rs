//! The session's state groups (named states a game sets, each playing a cue) and its ducking,
//! as collapsing sections of the bank browser.

use opentone_runtime::{AudioEngineHandle, Bus, Ducking, MAX_BUSES, StateGroup, StateVoice};

use crate::ui::icons::Icon;
use crate::ui::name_field::name_field;
use opentone_core::handlers::session;
use opentone_core::state::DawState;

/// How far the music and beds dip while the game asks, and a toggle to hear it.
pub fn ducking_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, duck: Ducking) {
    egui::CollapsingHeader::new("Ducking")
        .id_salt("ducking")
        .show(ui, |ui| {
            ui.small("While the game asks (duck / unduck), buses with Duck enabled dip.");
            let mut edited = duck;
            let mut changed = false;
            ui.horizontal(|ui| {
                let label = ui.label("Duck by");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut edited.depth_db)
                            .range(-60.0..=0.0)
                            .speed(0.1)
                            .suffix(" dB"),
                    )
                    .labelled_by(label.id)
                    .changed();
            });
            ui.horizontal(|ui| {
                for (name, ms) in [
                    ("attack", &mut edited.attack_ms),
                    ("release", &mut edited.release_ms),
                ] {
                    let label = ui.label(name);
                    changed |= ui
                        .add(egui::DragValue::new(ms).range(0..=10_000).suffix(" ms"))
                        .labelled_by(label.id)
                        .changed();
                }
            });
            if changed {
                session::set_ducking(engine, edited, crate::ui::drag::drag_under_way(ui));
            }
            let mut ducked = engine.is_ducked();
            if ui
                .checkbox(&mut ducked, "Duck")
                .on_hover_text("Hear it, as a game ducks for a line of dialogue")
                .changed()
            {
                if ducked {
                    engine.duck();
                } else {
                    while engine.is_ducked() {
                        engine.unduck();
                    }
                }
            }
        });
}

/// Named mixer buses: authoring gain, mute, ducking toggle, rename, add, and delete.
pub fn buses_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, buses: &[Bus]) {
    egui::CollapsingHeader::new("Buses")
        .id_salt("buses")
        .show(ui, |ui| {
            ui.small("Cues route through a named bus. Games drive bus levels with set_bus_volume.");
            let can_delete = buses.len() > 1;
            for bus in buses {
                ui.push_id(bus.id, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(name) = name_field(
                            ui,
                            ui.make_persistent_id(("bus_name", bus.id)),
                            &bus.name,
                            90.0,
                        )
                        .1
                        {
                            session::rename_bus(engine, bus.id, name);
                        }
                        let mut muted = bus.mute;
                        if ui
                            .toggle_value(&mut muted, "M")
                            .on_hover_text("Mute this bus")
                            .changed()
                        {
                            session::set_bus_mute(engine, bus.id, muted);
                        }
                        let mut ducks = bus.ducks;
                        if ui
                            .checkbox(&mut ducks, "Duck")
                            .on_hover_text("Dip this bus while ducking is active")
                            .changed()
                        {
                            session::set_bus_ducks(engine, bus.id, ducks);
                        }
                        if ui
                            .add_enabled(can_delete, Icon::Close.button(ui, "Delete bus").small())
                            .on_hover_text("Delete this bus")
                            .clicked()
                        {
                            session::delete_bus(engine, bus.id);
                        }
                    });
                    ui.horizontal(|ui| {
                        let label = ui.label("Volume");
                        let mut vol = bus.volume;
                        if ui
                            .add(
                                egui::Slider::new(&mut vol, 0.0..=2.0)
                                    .fixed_decimals(2)
                                    .show_value(true),
                            )
                            .labelled_by(label.id)
                            .changed()
                        {
                            session::set_bus_volume(
                                engine,
                                bus.id,
                                vol,
                                crate::ui::drag::drag_under_way(ui),
                            );
                        }
                    });
                });
            }
            if ui
                .add_enabled(buses.len() < MAX_BUSES, egui::Button::new("Add Bus"))
                .clicked()
            {
                session::add_bus(engine, buses);
            }
        });
}

/// The state groups, editable, each state with a button to set it while playing.
pub fn states_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, state: &DawState) {
    let Some(session) = &state.session else {
        return;
    };
    let groups = session.state_groups.clone();
    let cues: Vec<((u64, u64), String)> = state
        .banks
        .iter()
        .flat_map(|b| {
            b.cue_infos.iter().map(move |c| {
                let name = if state.banks.len() > 1 {
                    format!("{} / {}", b.name, c.name)
                } else {
                    c.name.clone()
                };
                ((b.id, c.id), name)
            })
        })
        .collect();
    egui::CollapsingHeader::new("States")
        .id_salt("states")
        .default_open(!groups.is_empty())
        .show(ui, |ui| {
            ui.small(
                "A game sets a group's state (set_state); its voice changes to the state's cue, \
                 as the cues' settings say.",
            );
            let mut remove = None;
            for (index, group) in groups.iter().enumerate() {
                ui.push_id(("state_group", index), |ui| {
                    let (edited, removed) = group_editor(ui, engine, group, &cues);
                    if let Some(edited) = edited {
                        session::set_state_group(engine, index, edited);
                    }
                    if removed {
                        remove = Some(index);
                    }
                    ui.separator();
                });
            }
            if let Some(index) = remove {
                session::delete_state_group(engine, index);
            }
            if ui.button("Add a state group").clicked() {
                session::add_state_group(engine, &groups);
            }
        });
}

/// A state group: its name, the voice it plays on, and its states. Returns the group as
/// edited, if it changed, and whether it was removed.
fn group_editor(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    group: &StateGroup,
    cues: &[((u64, u64), String)],
) -> (Option<StateGroup>, bool) {
    let mut edited = group.clone();
    let mut changed = false;
    let mut removed = false;
    ui.horizontal(|ui| {
        let label = ui.label("Group");
        // A name is sent once typed (Enter, or the field let go): the engine numbers one
        // another group has, which it would do to every keystroke on the way.
        let (field, renamed) = name_field(ui, ui.scope_id().with("name"), &group.name, 90.0);
        field.labelled_by(label.id);
        if let Some(name) = renamed {
            edited.name = name;
            changed = true;
        }
        removed = ui
            .add(Icon::Delete.button(ui, "Remove group").small())
            .on_hover_text("Remove group")
            .clicked();
    });
    changed |= voice_choice(ui, &mut edited);
    let now = engine.state(&group.name).map(str::to_string);
    let mut remove_state = None;
    for (i, named) in edited.states.iter_mut().enumerate() {
        ui.push_id(("state", i), |ui| {
            let current = now.as_deref() == Some(named.name.as_str());
            let (state_changed, state_removed) =
                state_row(ui, engine, &group.name, named, current, cues);
            changed |= state_changed;
            if state_removed {
                remove_state = Some(i);
            }
        });
    }
    if let Some(i) = remove_state {
        edited.states.remove(i);
        changed = true;
    }
    if ui.button("Add a state").clicked() {
        let state = session::new_state(&edited);
        edited.states.push(state);
        changed = true;
    }
    (changed.then_some(edited), removed)
}

/// Whether a group plays on the music or on a bed, and which bed.
fn voice_choice(ui: &mut egui::Ui, group: &mut StateGroup) -> bool {
    let on_bed = matches!(group.voice, StateVoice::Bed(_));
    let mut choice = on_bed;
    egui::ComboBox::from_label("Plays on")
        .selected_text(if choice { "a bed" } else { "the music" })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut choice, false, "the music");
            ui.selectable_value(&mut choice, true, "a bed");
        });
    let mut changed = choice != on_bed;
    if changed {
        group.voice = if choice {
            StateVoice::Bed(group.name.clone())
        } else {
            StateVoice::Music
        };
    }
    if let StateVoice::Bed(bed) = &mut group.voice {
        ui.horizontal(|ui| {
            let label = ui.label("Bed");
            changed |= ui
                .add(egui::TextEdit::singleline(bed).desired_width(90.0))
                .labelled_by(label.id)
                .on_hover_text("Groups naming the same bed share it")
                .changed();
        });
    }
    changed
}

/// One state of group `group_name`: set it as a game does (while the music plays), its
/// name, its cue. Returns whether it changed and whether it was removed.
fn state_row(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    group_name: &str,
    named: &mut opentone_runtime::NamedState,
    current: bool,
    cues: &[((u64, u64), String)],
) -> (bool, bool) {
    let cue_name = |key: Option<(u64, u64)>| match key {
        None => "nothing".to_string(),
        Some(key) => cues
            .iter()
            .find(|(k, _)| *k == key)
            .map_or("(gone)".to_string(), |(_, n)| n.clone()),
    };
    let mut changed = false;
    let mut removed = false;
    ui.horizontal(|ui| {
        let set = egui::Button::new(if current { "Set (now)" } else { "Set" });
        if ui
            .add_enabled(engine.is_playing(), set)
            .on_hover_text("Set this state, as a game does")
            .on_disabled_hover_text("While the music plays")
            .clicked()
        {
            engine.set_state(group_name, &named.name);
        }
        if let Some(name) = name_field(ui, ui.scope_id().with("name"), &named.name, 70.0).1 {
            named.name = name;
            changed = true;
        }
        egui::ComboBox::new("state_cue", "cue")
            .selected_text(cue_name(named.cue))
            .show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(&mut named.cue, None, "nothing")
                    .changed();
                for (key, name) in cues {
                    changed |= ui
                        .selectable_value(&mut named.cue, Some(*key), name)
                        .changed();
                }
            });
        removed = ui
            .add(Icon::Close.button(ui, "Remove state").small())
            .on_hover_text("Remove state")
            .clicked();
    });
    (changed, removed)
}
