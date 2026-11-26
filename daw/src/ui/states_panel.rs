//! The session's state groups (named states a game sets, each playing a cue) and its ducking,
//! as collapsing sections of the bank browser.

use eframe::egui;
use runtime::{AudioEngineHandle, Ducking, EngineMessage, NamedState, StateVoice};

use crate::state::DawState;
use crate::ui::icons::Icon;

/// How far the music and beds dip while the game asks, and a toggle to hear it.
pub fn ducking_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, duck: Ducking) {
    egui::CollapsingHeader::new("Ducking")
        .id_salt("ducking")
        .show(ui, |ui| {
            ui.small(
                "While the game asks (duck / unduck), the music and beds dip; stingers don't.",
            );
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
                engine.send(EngineMessage::SetDucking { duck: edited });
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
    let cue_name = |key: Option<(u64, u64)>| match key {
        None => "nothing".to_string(),
        Some(key) => cues
            .iter()
            .find(|(k, _)| *k == key)
            .map_or("(gone)".to_string(), |(_, n)| n.clone()),
    };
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
                    let mut edited = group.clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        let label = ui.label("Group");
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut edited.name).desired_width(90.0))
                            .labelled_by(label.id)
                            .changed();
                        if ui
                            .add(Icon::Delete.button(ui, "Remove group").small())
                            .on_hover_text("Remove group")
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                    let on_bed = matches!(edited.voice, StateVoice::Bed(_));
                    let mut choice = on_bed;
                    egui::ComboBox::from_label("Plays on")
                        .selected_text(if choice { "a bed" } else { "the music" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut choice, false, "the music");
                            ui.selectable_value(&mut choice, true, "a bed");
                        });
                    if choice != on_bed {
                        edited.voice = if choice {
                            StateVoice::Bed(edited.name.clone())
                        } else {
                            StateVoice::Music
                        };
                        changed = true;
                    }
                    if let StateVoice::Bed(bed) = &mut edited.voice {
                        ui.horizontal(|ui| {
                            let label = ui.label("Bed");
                            changed |= ui
                                .add(egui::TextEdit::singleline(bed).desired_width(90.0))
                                .labelled_by(label.id)
                                .on_hover_text("Groups naming the same bed share it")
                                .changed();
                        });
                    }
                    let now = engine.state(&group.name).map(str::to_string);
                    let mut remove_state = None;
                    for (i, named) in edited.states.iter_mut().enumerate() {
                        ui.push_id(("state", i), |ui| {
                            ui.horizontal(|ui| {
                                let current = now.as_deref() == Some(named.name.as_str());
                                if ui
                                    .add_enabled(
                                        engine.is_playing(),
                                        egui::Button::new(if current {
                                            "Set (now)"
                                        } else {
                                            "Set"
                                        }),
                                    )
                                    .on_hover_text("Set this state, as a game does")
                                    .on_disabled_hover_text("While the music plays")
                                    .clicked()
                                {
                                    engine.set_state(&group.name, &named.name);
                                }
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut named.name)
                                            .desired_width(70.0),
                                    )
                                    .changed();
                                egui::ComboBox::new("state_cue", "cue")
                                    .selected_text(cue_name(named.cue))
                                    .show_ui(ui, |ui| {
                                        changed |= ui
                                            .selectable_value(&mut named.cue, None, "nothing")
                                            .changed();
                                        for (key, name) in &cues {
                                            changed |= ui
                                                .selectable_value(&mut named.cue, Some(*key), name)
                                                .changed();
                                        }
                                    });
                                if ui
                                    .add(Icon::Close.button(ui, "Remove state").small())
                                    .on_hover_text("Remove state")
                                    .clicked()
                                {
                                    remove_state = Some(i);
                                }
                            });
                        });
                    }
                    if let Some(i) = remove_state {
                        edited.states.remove(i);
                        changed = true;
                    }
                    if ui.button("Add a state").clicked() {
                        edited.states.push(NamedState {
                            name: format!("State {}", edited.states.len() + 1),
                            cue: None,
                        });
                        changed = true;
                    }
                    if changed {
                        engine.send(EngineMessage::SetStateGroup {
                            index,
                            group: edited,
                        });
                    }
                    ui.separator();
                });
            }
            if let Some(index) = remove {
                engine.send(EngineMessage::DeleteStateGroup { index });
            }
            if ui.button("Add a state group").clicked() {
                engine.send(EngineMessage::AddStateGroup {
                    name: format!("Group {}", groups.len() + 1),
                });
            }
        });
}
