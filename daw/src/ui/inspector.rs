use crate::ui::icons::Icon;
use crate::{AudioEngineHandle, state::DawState, utils::name_field::name_field};
use eframe::egui;
use file_format::behavior::{behavior_from_params, behavior_params};
use file_format::project::model::{
    CmpOp, ConditionPredicate, ConditionRule, ConditionStrategy, ConditionalSpec, CrossfadeSpec,
    ElementPlaybackMode,
};
use runtime::{ClipInfo, ElementInfo, ElementType, EngineMessage};

/// Lowest clip gain the gain control reaches, in decibels.
pub const MIN_CLIP_GAIN_DB: f32 = -60.0;

/// Side panel editing what is selected: an element's behavior settings (crossfade curve,
/// conditional rules) or a clip's gain. Also lists the engine parameters the session's rules
/// read, so they can be tried out while playing.
pub struct Inspector;

impl Inspector {
    pub fn show(state: &mut DawState, engine: &mut AudioEngineHandle, parent: &mut egui::Ui) {
        egui::Panel::right("inspector")
            .default_size(280.0)
            .resizable(true)
            .show(parent, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Inspector");
                    let (Some(bank_id), Some(cue_id)) =
                        (state.current_bank_id, state.current_cue_id)
                    else {
                        ui.label("No cue selected");
                        return;
                    };
                    let selected_clip = state.selection.selected_clip_id.and_then(|id| {
                        elements(state).find_map(|e| e.clips.iter().find(|c| c.id == id).cloned())
                    });
                    let selected_element = state
                        .selection
                        .selected_element_id
                        .and_then(|id| elements(state).find(|e| e.id == id).cloned());
                    if let Some(clip) = &selected_clip {
                        clip_section(ui, engine, clip);
                    } else if let Some(element) = &selected_element {
                        element_section(ui, engine, state, (bank_id, cue_id), element);
                    } else {
                        ui.label("Select an element or a clip to edit its settings.");
                    }
                    parameters_section(ui, engine, state);
                });
            });
    }
}

fn elements(state: &DawState) -> impl Iterator<Item = &ElementInfo> {
    state
        .current_cue()
        .into_iter()
        .flat_map(|cue| cue.layers.iter())
        .flat_map(|layer| layer.elements.iter())
}

fn clip_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, clip: &ClipInfo) {
    ui.strong(format!("Clip: {}", clip.name));
    if !clip.is_loaded {
        ui.small("Audio not loaded (bank unloaded)");
    }
    let silent = clip.gain_db == f32::NEG_INFINITY;
    let mut gain_db = clip.gain_db.max(MIN_CLIP_GAIN_DB);
    ui.horizontal(|ui| {
        ui.label("Gain");
        let drag = ui.add_enabled(
            !silent,
            egui::DragValue::new(&mut gain_db)
                .range(MIN_CLIP_GAIN_DB..=runtime::handle::MAX_CLIP_GAIN_DB)
                .speed(0.1)
                .fixed_decimals(1)
                .suffix(" dB"),
        );
        let mut send = |gain_db: f32| {
            engine.send(EngineMessage::SetClipGain {
                clip_id: clip.id,
                gain_db,
            })
        };
        if drag.changed() {
            send(gain_db);
        }
        if ui
            .small_button("0")
            .on_hover_text("Reset to 0 dB")
            .clicked()
        {
            send(0.0);
        }
        let mut off = silent;
        if ui
            .checkbox(&mut off, "Silent")
            .on_hover_text("Gain of minus infinity")
            .changed()
        {
            send(if off { f32::NEG_INFINITY } else { 0.0 });
        }
    });
}

fn element_section(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    state: &DawState,
    (bank_id, cue_id): (u64, u64),
    element: &ElementInfo,
) {
    ui.strong(format!("Element: {}", element.name));
    // What playback is doing with it: the pass and the clips chosen.
    match state.element_activity.get(&element.id) {
        Some(activity) => {
            let chosen: Vec<&str> = element
                .clips
                .iter()
                .enumerate()
                .filter(|(i, _)| *i < 64 && activity.clips & (1 << i) != 0)
                .map(|(_, c)| c.name.as_str())
                .collect();
            let playing = if chosen.is_empty() {
                "playhead outside it".to_string()
            } else {
                format!("playing {}", chosen.join(", "))
            };
            ui.label(format!("Pass {}: {playing}", activity.pass));
        }
        None => {
            ui.weak("Not played yet");
        }
    }
    ui.horizontal(|ui| {
        let label = ui.label("Name");
        let id = egui::Id::unique(("element_name", bank_id, cue_id, element.id));
        let (field, renamed) = name_field(ui, id, &element.name, 180.0);
        field.labelled_by(label.id);
        if let Some(new_name) = renamed {
            engine.send(EngineMessage::RenameElementInCue {
                bank_id,
                cue_id,
                element_id: element.id,
                new_name,
            });
        }
    });
    timing_fields(ui, engine, state, (bank_id, cue_id), element);
    let mut element_type = element.element_type;
    egui::ComboBox::from_label("Type")
        .selected_text(element_type.name())
        .show_ui(ui, |ui| {
            for t in ElementType::all() {
                ui.selectable_value(&mut element_type, *t, t.name());
            }
        });
    if element_type != element.element_type {
        engine.send(EngineMessage::SetElementTypeInCue {
            bank_id,
            cue_id,
            element_id: element.id,
            element_type,
        });
    }

    let kind = match element.element_type {
        ElementType::Crossfade => "Crossfade",
        ElementType::Conditional => "Conditional",
        _ => {
            ui.small(match element.element_type {
                ElementType::Sequential => "Plays the next clip on each pass and holds the last.",
                ElementType::RoundRobin => "Plays the next clip on each pass, wrapping around.",
                _ => "Plays a random clip on each pass, never the same twice in a row.",
            });
            return;
        }
    };
    let mut mode = behavior_from_params(kind, element.behavior_params.as_ref());
    let changed = match &mut mode {
        ElementPlaybackMode::Crossfade(spec) => crossfade_editor(ui, spec),
        ElementPlaybackMode::Conditional(spec) => {
            conditional_editor(ui, spec, element, state.sample_rate)
        }
        _ => false,
    };
    if changed {
        engine.send(EngineMessage::SetElementBehaviorParams {
            bank_id,
            cue_id,
            element_id: element.id,
            params: behavior_params(&mode),
        });
    }
}

fn crossfade_editor(ui: &mut egui::Ui, spec: &mut CrossfadeSpec) -> bool {
    let equal_power = spec.curve.as_deref() == Some("EqualPower");
    let mut choice = equal_power;
    egui::ComboBox::from_label("Curve")
        .selected_text(if choice { "Equal power" } else { "Linear" })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut choice, false, "Linear")
                .on_hover_text("Gains sum to one: for takes of the same material");
            ui.selectable_value(&mut choice, true, "Equal power")
                .on_hover_text("Powers sum to one: no dip between unrelated material");
        });
    if choice == equal_power {
        return false;
    }
    spec.curve = Some(if choice { "EqualPower" } else { "Linear" }.to_string());
    true
}

fn conditional_editor(
    ui: &mut egui::Ui,
    spec: &mut ConditionalSpec,
    element: &ElementInfo,
    sample_rate: u32,
) -> bool {
    let mut changed = false;
    let clip_label = |index: u32| match element.clips.get(index as usize) {
        Some(clip) => format!("{}: {}", index + 1, clip.name),
        None => format!("{}: (no clip)", index + 1),
    };
    let clip_count = element.clips.len() as u32;

    let strategy_name = |s: &ConditionStrategy| match s {
        ConditionStrategy::FirstMatch => "First match",
        ConditionStrategy::Weighted => "Weighted mix",
        ConditionStrategy::AllPass => "Equal mix",
    };
    egui::ComboBox::from_label("Strategy")
        .selected_text(strategy_name(&spec.strategy))
        .show_ui(ui, |ui| {
            for (strategy, hint) in [
                (
                    ConditionStrategy::FirstMatch,
                    "The first rule that holds (lowest priority number first) picks the clip",
                ),
                (
                    ConditionStrategy::Weighted,
                    "The clips of all rules that hold play together, mixed by weight",
                ),
                (
                    ConditionStrategy::AllPass,
                    "The clips of all rules that hold play together at equal level",
                ),
            ] {
                let selected = strategy_name(&spec.strategy) == strategy_name(&strategy);
                if ui
                    .selectable_label(selected, strategy_name(&strategy))
                    .on_hover_text(hint)
                    .clicked()
                    && !selected
                {
                    spec.strategy = strategy;
                    changed = true;
                }
            }
        });

    let mut default_clip = spec.default_clip;
    egui::ComboBox::from_label("Otherwise")
        .selected_text(default_clip.map_or("First clip".to_string(), clip_label))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut default_clip, None, "First clip");
            for index in 0..clip_count {
                ui.selectable_value(&mut default_clip, Some(index), clip_label(index));
            }
        })
        .response
        .on_hover_text("The clip played when no rule holds");
    if default_clip != spec.default_clip {
        spec.default_clip = default_clip;
        changed = true;
    }

    ui.separator();
    let first_match = matches!(spec.strategy, ConditionStrategy::FirstMatch);
    let weighted = matches!(spec.strategy, ConditionStrategy::Weighted);
    let mut remove = None;
    for (index, rule) in spec.rules.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Rule {}", index + 1));
                if ui
                    .add(Icon::Close.button(ui, "Remove rule").small())
                    .on_hover_text("Remove rule")
                    .clicked()
                {
                    remove = Some(index);
                }
            });
            changed |= predicate_editor(ui, &mut rule.predicate, sample_rate);
            let mut target = rule.target_clip;
            egui::ComboBox::from_label("plays")
                .selected_text(clip_label(target))
                .show_ui(ui, |ui| {
                    for clip in 0..clip_count.max(target + 1) {
                        ui.selectable_value(&mut target, clip, clip_label(clip));
                    }
                });
            if target != rule.target_clip {
                rule.target_clip = target;
                changed = true;
            }
            ui.horizontal(|ui| {
                if first_match {
                    let mut priority = rule.priority.unwrap_or(0);
                    ui.label("Priority");
                    if ui
                        .add(egui::DragValue::new(&mut priority).speed(0.1))
                        .on_hover_text("Rules are tried from the lowest number up")
                        .changed()
                    {
                        rule.priority = Some(priority);
                        changed = true;
                    }
                }
                if weighted {
                    let mut weight = rule.weight.unwrap_or(1.0);
                    ui.label("Weight");
                    if ui
                        .add(
                            egui::DragValue::new(&mut weight)
                                .range(0.0..=100.0)
                                .speed(0.01),
                        )
                        .changed()
                    {
                        rule.weight = Some(weight);
                        changed = true;
                    }
                }
            });
            ui.separator();
        });
    }
    if let Some(index) = remove {
        spec.rules.remove(index);
        changed = true;
    }
    if ui.button("Add rule").clicked() {
        spec.rules.push(ConditionRule {
            predicate: ConditionPredicate::Always,
            target_clip: 0,
            weight: None,
            priority: None,
        });
        changed = true;
    }
    changed
}

fn predicate_kind(predicate: &ConditionPredicate) -> &'static str {
    match predicate {
        ConditionPredicate::Always => "Always",
        ConditionPredicate::PlayheadRange { .. } => "Playhead in range",
        ConditionPredicate::LoopCountModulo { .. } => "Every Nth pass",
        ConditionPredicate::RandomChance { .. } => "Chance",
        ConditionPredicate::ExternalParamCmp { .. } => "Parameter",
    }
}

fn predicate_editor(
    ui: &mut egui::Ui,
    predicate: &mut ConditionPredicate,
    sample_rate: u32,
) -> bool {
    let mut changed = false;
    let rate = sample_rate.max(1) as f64;
    egui::ComboBox::from_label("when")
        .selected_text(predicate_kind(predicate))
        .show_ui(ui, |ui| {
            let templates = [
                ConditionPredicate::Always,
                ConditionPredicate::PlayheadRange {
                    start: 0,
                    end: sample_rate as u64,
                },
                ConditionPredicate::LoopCountModulo {
                    modulo: 2,
                    equals: 0,
                },
                ConditionPredicate::RandomChance { probability: 0.5 },
                ConditionPredicate::ExternalParamCmp {
                    key: "parameter".to_string(),
                    op: CmpOp::Gt,
                    value: 0.5,
                },
            ];
            for template in templates {
                let kind = predicate_kind(&template);
                let selected = predicate_kind(predicate) == kind;
                if ui.selectable_label(selected, kind).clicked() && !selected {
                    *predicate = template;
                    changed = true;
                }
            }
        });
    ui.horizontal(|ui| match predicate {
        ConditionPredicate::Always => {}
        ConditionPredicate::PlayheadRange { start, end } => {
            // Stored in samples on the cue timeline; edited in seconds.
            let mut from = *start as f64 / rate;
            let mut to = *end as f64 / rate;
            fn seconds(value: &mut f64) -> egui::DragValue<'_> {
                egui::DragValue::new(value)
                    .range(0.0..=f64::MAX)
                    .speed(0.01)
                    .fixed_decimals(3)
                    .suffix(" s")
            }
            ui.label("from");
            let from_changed = ui.add(seconds(&mut from)).changed();
            ui.label("to");
            let to_changed = ui.add(seconds(&mut to)).changed();
            if from_changed || to_changed {
                *start = (from * rate).round() as u64;
                *end = (to * rate).round() as u64;
                changed = true;
            }
        }
        ConditionPredicate::LoopCountModulo { modulo, equals } => {
            ui.label("every");
            changed |= ui
                .add(egui::DragValue::new(modulo).range(1..=1024).speed(0.1))
                .changed();
            ui.label("passes, on pass");
            let last = modulo.saturating_sub(1);
            *equals = (*equals).min(last);
            changed |= ui
                .add(egui::DragValue::new(equals).range(0..=last).speed(0.1))
                .on_hover_text("Passes count from 0")
                .changed();
        }
        ConditionPredicate::RandomChance { probability } => {
            let mut percent = *probability * 100.0;
            if ui
                .add(
                    egui::DragValue::new(&mut percent)
                        .range(0.0..=100.0)
                        .speed(0.5)
                        .fixed_decimals(0)
                        .suffix(" %"),
                )
                .on_hover_text("Drawn once per pass")
                .changed()
            {
                *probability = percent / 100.0;
                changed = true;
            }
        }
        ConditionPredicate::ExternalParamCmp { key, op, value } => {
            changed |= ui
                .add(egui::TextEdit::singleline(key).desired_width(90.0))
                .on_hover_text("Name of the engine parameter")
                .changed();
            let op_text = |op: &CmpOp| match op {
                CmpOp::Lt => "<",
                CmpOp::Le => "≤",
                CmpOp::Eq => "=",
                CmpOp::Ge => "≥",
                CmpOp::Gt => ">",
                CmpOp::Ne => "≠",
            };
            egui::ComboBox::from_id_salt("op")
                .width(36.0)
                .selected_text(op_text(op))
                .show_ui(ui, |ui| {
                    for candidate in [
                        CmpOp::Lt,
                        CmpOp::Le,
                        CmpOp::Eq,
                        CmpOp::Ge,
                        CmpOp::Gt,
                        CmpOp::Ne,
                    ] {
                        let selected = op_text(op) == op_text(&candidate);
                        if ui.selectable_label(selected, op_text(&candidate)).clicked() && !selected
                        {
                            *op = candidate;
                            changed = true;
                        }
                    }
                });
            changed |= ui.add(egui::DragValue::new(value).speed(0.01)).changed();
        }
    });
    changed
}

/// Values of the engine parameters the session's rules read. A game sets these at run time;
/// here they are set by hand to hear what the rules do. They are not saved with the project.
fn parameters_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, state: &DawState) {
    let Some(session) = &state.session else {
        return;
    };
    if session.parameters.is_empty() {
        return;
    }
    ui.separator();
    ui.strong("Parameters");
    ui.small("Test values for the parameters that rules read; not saved.");
    for (name, value) in &session.parameters {
        let mut value = *value;
        ui.horizontal(|ui| {
            if ui
                .add(egui::DragValue::new(&mut value).speed(0.01))
                .changed()
            {
                engine.set_parameter(name, value);
            }
            ui.label(name);
        });
    }
}

/// Shortest element the timing fields allow, in seconds.
const MIN_ELEMENT_SECONDS: f64 = 0.01;

/// The element's start and length in seconds, editable. Dragging a field moves the element
/// continuously, as one undo step.
fn timing_fields(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    state: &DawState,
    (bank_id, cue_id): (u64, u64),
    element: &ElementInfo,
) {
    let rate = state.sample_rate as f64;
    let mut start = element.start_time_samples as f64 / rate;
    let mut length = element.duration_samples as f64 / rate;
    let mut changed = false;
    ui.horizontal(|ui| {
        for (name, value, min) in [
            ("Start", &mut start, 0.0),
            ("Length", &mut length, MIN_ELEMENT_SECONDS),
        ] {
            let label = ui.label(name);
            changed |= ui
                .add(
                    egui::DragValue::new(value)
                        .range(min..=f64::MAX)
                        .speed(0.01)
                        .max_decimals(3)
                        .suffix(" s"),
                )
                .labelled_by(label.id)
                .changed();
        }
    });
    if changed {
        engine.send(EngineMessage::MoveElementInCue {
            bank_id,
            cue_id,
            element_id: element.id,
            new_layer_id: element.layer_id,
            new_start_time_samples: (start * rate).round() as u64,
            new_duration_samples: ((length * rate).round() as u64).max(1),
        });
    }
}
