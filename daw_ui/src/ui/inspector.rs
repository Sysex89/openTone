use crate::ui::curve_editor::curve_editor;
use crate::ui::icons::Icon;
use crate::ui::timeline_marks::op_text;
use crate::{AudioEngineHandle, ui::name_field::name_field};
use opentone_core::handlers::cue_edits::{self, CueEdits, MIN_ELEMENT_SECONDS};
use opentone_core::handlers::{clip_edit, parameters};
use opentone_core::state::DawState;
use opentone_format::behavior::DEFAULT_SWITCH_FADE_MS;
use opentone_format::behavior::{
    behavior_from_params, behavior_params, random_params, random_spec,
};
use opentone_format::project::model::{
    CmpOp, ConditionPredicate, ConditionRule, ConditionStrategy, ConditionalSpec, CrossfadeSpec,
    ElementPlaybackMode, RandomSpec, SwitchOn, SwitchSpec,
};
use opentone_runtime::element::{CompiledConditional, FallbackStanding, RuleStanding};
use opentone_runtime::{
    ClipInfo, Effect, EffectKind, ElementInfo, ElementType, Follow, LayerInfo, ParameterDef,
    ParameterInfo, VolumeCurve,
};
use opentone_runtime::{
    CmpOp as ParamOp, Enter, EnterAt, ExitAt, Jump, JumpAt, JumpTo, Leave, Marker, StingerAt,
    TempoMarker,
};

/// Lowest clip gain the gain control reaches, in decibels.
pub const MIN_CLIP_GAIN_DB: f32 = -60.0;

/// Side panel editing what is selected: an element's behavior settings (crossfade curve,
/// conditional rules) or a clip's gain. Also lists the engine parameters, to define them and
/// try them out while playing.
pub struct Inspector;

/// The cue the inspector shows, and where its sections' edits go.
struct CueCtx<'a> {
    edits: CueEdits<'a>,
    state: &'a DawState,
}

impl Inspector {
    /// Draw the Inspector pane inside a right-side [`egui::Panel`].
    pub fn show(state: &mut DawState, engine: &mut AudioEngineHandle, parent: &mut egui::Ui) {
        egui::Panel::right("inspector")
            .default_size(280.0)
            .resizable(true)
            .show(parent, |ui| {
                Self::show_contents(state, engine, ui);
            });
    }

    /// Draw the Inspector pane into any host `Ui` (such as a dock tab or side panel).
    pub fn show_contents(state: &mut DawState, engine: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        ui.push_id("inspector", |ui| {
            Self::contents(state, engine, ui);
        });
    }

    fn contents(state: &mut DawState, engine: &mut AudioEngineHandle, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Inspector");
            let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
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
            let selected_layer = state.selection.selected_layer_id.and_then(|id| {
                state
                    .current_cue()?
                    .layers
                    .iter()
                    .find(|l| l.id == id)
                    .cloned()
            });
            let mut ctx = CueCtx {
                edits: CueEdits::new(&mut *engine, bank_id, cue_id)
                    .during_drag(crate::ui::drag::drag_under_way(ui)),
                state: &*state,
            };
            if let Some(clip) = &selected_clip {
                clip_section(ui, engine, clip, state.sample_rate);
            } else if let Some(element) = &selected_element {
                element_section(ui, &mut ctx, element);
            } else if let Some(layer) = &selected_layer {
                track_section(ui, &mut ctx, layer);
            } else if let Some(marker) = state.selection.selected_marker_id.and_then(|id| {
                state
                    .current_cue()?
                    .markers
                    .iter()
                    .find(|m| m.id == id)
                    .cloned()
            }) {
                marker_section(ui, &mut ctx, &marker);
            } else if let Some(jump) = state.selection.selected_jump_id.and_then(|id| {
                state
                    .current_cue()?
                    .jumps
                    .iter()
                    .find(|j| j.id == id)
                    .cloned()
            }) {
                jump_section(ui, &mut ctx, &jump);
            } else if let Some(tempo) = state.selection.selected_tempo_id.and_then(|id| {
                state
                    .current_cue()?
                    .tempo
                    .iter()
                    .find(|t| t.id == id)
                    .cloned()
            }) {
                tempo_section(ui, &mut ctx, &tempo);
            } else {
                ui.label(
                    "Select an element, a clip or a track (by its header) to edit its \
                     settings.",
                );
                if let Some(cue) = state.current_cue().cloned() {
                    ui.separator();
                    cue_section(ui, &mut ctx, &cue);
                }
            }
            parameters_section(ui, engine, state);
        });
    }
}

/// A number of seconds, as a field; `samples` at `rate` in and out.
fn seconds_field(ui: &mut egui::Ui, name: &str, samples: &mut u64, rate: u32) -> bool {
    let rate = rate.max(1) as f64;
    let mut seconds = *samples as f64 / rate;
    let label = ui.label(name);
    let changed = ui
        .add(
            egui::DragValue::new(&mut seconds)
                .range(0.0..=f64::MAX)
                .speed(0.01)
                .max_decimals(3)
                .suffix(" s"),
        )
        .labelled_by(label.id)
        .changed();
    if changed {
        *samples = (seconds * rate).round() as u64;
    }
    changed
}

/// A marker: its name and position.
fn marker_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, marker: &Marker) {
    let state = ctx.state;
    let edits = &mut ctx.edits;
    ui.strong(format!("Marker: {}", marker.name));
    ui.horizontal(|ui| {
        let label = ui.label("Name");
        let id = egui::Id::unique(("marker_name", edits.bank_id, edits.cue_id, marker.id));
        let (field, renamed) = name_field(ui, id, &marker.name, 160.0);
        field.labelled_by(label.id).on_hover_text(
            "Several markers may share a name: a change of cue or a jump can wait for the \
             next marker of a name",
        );
        if let Some(name) = renamed {
            edits.set_marker(marker.id, name, marker.position);
        }
    });
    ui.horizontal(|ui| {
        let mut position = marker.position;
        if seconds_field(ui, "Position", &mut position, state.sample_rate) {
            edits.set_marker(marker.id, marker.name.clone(), position);
        }
    });
}

/// A tempo marker: where, the tempo and the metre.
fn tempo_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, tempo: &TempoMarker) {
    let state = ctx.state;
    ui.strong(format!(
        "Tempo marker: {}",
        crate::ui::timeline_marks::tempo_text(tempo)
    ));
    ui.small(
        "From here to the next tempo marker, beats fall evenly at this tempo, in bars of this \
         metre. The marker starts a bar.",
    );
    let mut edited = tempo.clone();
    let mut changed = false;
    let mut continues = false;
    ui.horizontal(|ui| {
        changed |= seconds_field(ui, "Position", &mut edited.position, state.sample_rate);
    });
    ui.horizontal(|ui| {
        let label = ui.label("Tempo");
        let response = ui
            .add(
                egui::DragValue::new(&mut edited.bpm)
                    .range(1.0..=999.0)
                    .speed(0.1)
                    .max_decimals(3)
                    .suffix(" BPM"),
            )
            .labelled_by(label.id)
            .on_hover_text("Beats a minute; any decimal tempo");
        if response.changed() {
            changed = true;
            continues |= response.dragged() && !response.drag_started();
        }
    });
    ui.horizontal(|ui| {
        let metre = ui.label("Metre");
        let label = metre.clone();
        changed |= ui
            .add(egui::DragValue::new(&mut edited.beats_per_bar).range(1..=64))
            .labelled_by(label.id)
            .on_hover_text("Beats in a bar")
            .changed();
        ui.label("/");
        egui::ComboBox::from_id_salt(("beat_unit", tempo.id))
            .selected_text(edited.beat_unit.to_string())
            .width(40.0)
            .show_ui(ui, |ui| {
                for unit in [1, 2, 4, 8, 16, 32] {
                    changed |= ui
                        .selectable_value(&mut edited.beat_unit, unit, unit.to_string())
                        .changed();
                }
            })
            .response
            .labelled_by(metre.id)
            .on_hover_text("The note value of a beat: 4 for crotchets, 8 for quavers");
    });
    if changed {
        ctx.edits.set_tempo_marker(edited, continues);
    }
}

/// The distinct names of a cue's markers, in timeline order.
fn marker_names(markers: &[Marker]) -> Vec<String> {
    let mut sorted: Vec<&Marker> = markers.iter().collect();
    sorted.sort_by_key(|m| m.position);
    let mut names: Vec<String> = Vec::new();
    for marker in sorted {
        if !names.contains(&marker.name) {
            names.push(marker.name.clone());
        }
    }
    names
}

/// A name filter for "the next marker": empty for any marker.
fn marker_filter(ui: &mut egui::Ui, named: &mut Option<String>, label: &str) -> bool {
    let mut text = named.clone().unwrap_or_default();
    let name = ui.label(label);
    let changed = ui
        .add(egui::TextEdit::singleline(&mut text).desired_width(90.0))
        .labelled_by(name.id)
        .on_hover_text("Only markers of this name; empty for any marker")
        .changed();
    if changed {
        *named = (!text.is_empty()).then_some(text);
    }
    changed
}

/// A jump region: where it is, when it jumps, where to.
fn jump_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, jump: &Jump) {
    let state = ctx.state;
    ui.strong("Jump region");
    ui.small(
        "While its condition holds, the playhead jumps when it reaches the region's end or \
         the next marker inside it: to the region's start (a loop) or to a marker.",
    );
    let mut edited = jump.clone();
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= seconds_field(ui, "Start", &mut edited.start, state.sample_rate);
        changed |= seconds_field(ui, "End", &mut edited.end, state.sample_rate);
    });

    let mut conditional = edited.condition.is_some();
    egui::ComboBox::from_label("When")
        .selected_text(if conditional {
            "a parameter says"
        } else {
            "always"
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut conditional, false, "always");
            ui.selectable_value(&mut conditional, true, "a parameter says");
        });
    if conditional != edited.condition.is_some() {
        edited.condition = conditional.then(|| cue_edits::new_jump_condition(state));
        changed = true;
    }
    if let Some(condition) = &mut edited.condition {
        ui.horizontal(|ui| {
            let label = ui.label("Parameter");
            changed |= ui
                .add(egui::TextEdit::singleline(&mut condition.key).desired_width(90.0))
                .labelled_by(label.id)
                .changed();
            egui::ComboBox::from_id_salt("jump_op")
                .width(40.0)
                .selected_text(op_text(condition.op))
                .show_ui(ui, |ui| {
                    for op in [
                        ParamOp::Lt,
                        ParamOp::Le,
                        ParamOp::Eq,
                        ParamOp::Ge,
                        ParamOp::Gt,
                        ParamOp::Ne,
                    ] {
                        changed |= ui
                            .selectable_value(&mut condition.op, op, op_text(op))
                            .changed();
                    }
                });
            let value = ui.label("value");
            changed |= ui
                .add(egui::DragValue::new(&mut condition.value).speed(0.01))
                .labelled_by(value.id)
                .changed();
        });
    }

    let jump_text = |at: &JumpAt| match at {
        JumpAt::End => "its end",
        JumpAt::NextMarker { .. } => "the next marker",
        JumpAt::NextBeat => "the next beat",
        JumpAt::NextBar => "the next bar",
    };
    egui::ComboBox::from_label("Jump at")
        .selected_text(jump_text(&edited.at))
        .show_ui(ui, |ui| {
            for option in [
                JumpAt::End,
                JumpAt::NextMarker { named: None },
                JumpAt::NextBeat,
                JumpAt::NextBar,
            ] {
                let selected =
                    std::mem::discriminant(&option) == std::mem::discriminant(&edited.at);
                if ui.selectable_label(selected, jump_text(&option)).clicked() && !selected {
                    edited.at = option;
                    changed = true;
                }
            }
        });
    if let JumpAt::NextMarker { named } = &mut edited.at {
        ui.horizontal(|ui| changed |= marker_filter(ui, named, "named"));
    }

    let markers = state
        .current_cue()
        .map(|c| c.markers.clone())
        .unwrap_or_default();
    let to_text = |to: &JumpTo| match to {
        JumpTo::Start => "its start".to_string(),
        JumpTo::Marker(name) => format!("marker \"{name}\""),
    };
    egui::ComboBox::from_label("To")
        .selected_text(to_text(&edited.to))
        .show_ui(ui, |ui| {
            changed |= ui
                .selectable_value(&mut edited.to, JumpTo::Start, "its start")
                .changed();
            for name in marker_names(&markers) {
                let to = JumpTo::Marker(name);
                let text = to_text(&to);
                changed |= ui.selectable_value(&mut edited.to, to, text).changed();
            }
        });
    if let JumpTo::Marker(name) = &edited.to
        && !markers.iter().any(|m| &m.name == name)
    {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("No marker \"{name}\": it never jumps"),
        );
    }
    let holds = edited
        .condition
        .as_ref()
        .is_none_or(|c| c.holds(ctx.edits.engine().parameter_now(&c.key)));
    ui.small(if holds {
        "With the parameters as they are, it jumps."
    } else {
        "With the parameters as they are, it does not jump."
    });
    if changed {
        ctx.edits.set_jump(edited);
    }
}

/// A cue's name as the editor shows it among cues: with its bank if there are several.
fn cue_label(state: &DawState, key: (u64, u64)) -> String {
    let bank = state.banks.iter().find(|b| b.id == key.0);
    let cue = bank.and_then(|b| b.cue_infos.iter().find(|c| c.id == key.1));
    match (bank, cue) {
        (Some(bank), Some(cue)) if state.banks.len() > 1 => format!("{} / {}", bank.name, cue.name),
        (_, Some(cue)) => cue.name.clone(),
        _ => "(gone)".to_string(),
    }
}

/// Every cue of the session, as `(bank, cue)`.
fn all_cues(state: &DawState) -> Vec<(u64, u64)> {
    state
        .banks
        .iter()
        .flat_map(|b| b.cue_infos.iter().map(move |c| (b.id, c.id)))
        .collect()
}

/// A number of milliseconds, as a field.
fn ms_field(ui: &mut egui::Ui, name: &str, ms: &mut u32, hover: &str) -> bool {
    let label = ui.label(name);
    ui.add(
        egui::DragValue::new(ms)
            .range(0..=60_000)
            .speed(1.0)
            .suffix(" ms"),
    )
    .labelled_by(label.id)
    .on_hover_text(hover)
    .changed()
}

/// A crossfade curve stored as the engine's, through `curve_combo`.
fn engine_curve_combo(
    ui: &mut egui::Ui,
    label: &str,
    curve: &mut opentone_runtime::CrossfadeCurve,
) -> bool {
    let mut name = match curve {
        opentone_runtime::CrossfadeCurve::Linear => None,
        opentone_runtime::CrossfadeCurve::EqualPower => Some("EqualPower".to_string()),
    };
    if !curve_combo(ui, label, &mut name, false) {
        return false;
    }
    *curve = opentone_runtime::CrossfadeCurve::from_name(
        name.as_deref(),
        opentone_runtime::CrossfadeCurve::Linear,
    );
    true
}

/// How a change leaves a cue: when, the fade out and the tail.
fn leave_editor(ui: &mut egui::Ui, leave: &mut Leave, session_fade_ms: u32) -> bool {
    let mut changed = false;
    let exit_text = |exit: &ExitAt| match exit {
        ExitAt::Now => "at once",
        ExitAt::NextMarker { .. } => "at the next marker",
        ExitAt::NextBeat => "on the next beat",
        ExitAt::NextBar => "on the next bar",
        ExitAt::LoopEnd => "at the end of the loop",
        ExitAt::CueEnd => "at the end of the cue",
    };
    egui::ComboBox::from_label("Leave")
        .selected_text(exit_text(&leave.exit))
        .show_ui(ui, |ui| {
            for option in [
                ExitAt::Now,
                ExitAt::NextMarker { named: None },
                ExitAt::NextBeat,
                ExitAt::NextBar,
                ExitAt::LoopEnd,
                ExitAt::CueEnd,
            ] {
                let selected =
                    std::mem::discriminant(&option) == std::mem::discriminant(&leave.exit);
                if ui.selectable_label(selected, exit_text(&option)).clicked() && !selected {
                    leave.exit = option;
                    changed = true;
                }
            }
        })
        .response
        .on_hover_text("When a change to another cue leaves this one");
    if let ExitAt::NextMarker { named } = &mut leave.exit {
        ui.horizontal(|ui| changed |= marker_filter(ui, named, "named"));
    }
    ui.horizontal(|ui| {
        let mut own = leave.fade_out_ms.is_some();
        if ui
            .checkbox(&mut own, "Fade out over")
            .on_hover_text(format!(
                "Unticked: the session's fade time ({session_fade_ms} ms)"
            ))
            .changed()
        {
            leave.fade_out_ms = own.then_some(session_fade_ms);
            changed = true;
        }
        if let Some(ms) = &mut leave.fade_out_ms {
            changed |= ui
                .add(egui::DragValue::new(ms).range(0..=60_000).suffix(" ms"))
                .changed();
        }
    });
    changed |= engine_curve_combo(ui, "Fade out curve", &mut leave.fade_out_curve);
    ui.horizontal(|ui| {
        changed |= ms_field(
            ui,
            "Tail",
            &mut leave.tail_ms,
            "How long the cue rings on past its exit point; the fade out ends there",
        );
    });
    changed
}

/// How a change enters a cue: where, its pickup and its fade in.
fn enter_editor(ui: &mut egui::Ui, enter: &mut Enter, markers: &[Marker]) -> bool {
    let mut changed = false;
    let entry_text = |entry: &EnterAt| match entry {
        EnterAt::Start => "at the start".to_string(),
        EnterAt::Marker(name) => format!("at marker \"{name}\""),
        EnterAt::SamePosition => "where the other cue was".to_string(),
        EnterAt::ResumePosition => "where this cue left off".to_string(),
    };
    egui::ComboBox::from_label("Enter")
        .selected_text(entry_text(&enter.entry))
        .show_ui(ui, |ui| {
            let mut options = vec![
                EnterAt::Start,
                EnterAt::SamePosition,
                EnterAt::ResumePosition,
            ];
            options.extend(marker_names(markers).into_iter().map(EnterAt::Marker));
            for option in options {
                let text = entry_text(&option);
                changed |= ui
                    .selectable_value(&mut enter.entry, option, text)
                    .changed();
            }
        })
        .response
        .on_hover_text("Where a change to this cue starts playing it");
    let pickup_text = |pickup: &Option<String>| match pickup {
        None => "none".to_string(),
        Some(name) => format!("marker \"{name}\""),
    };
    egui::ComboBox::from_label("Pickup from")
        .selected_text(pickup_text(&enter.pickup_from))
        .show_ui(ui, |ui| {
            changed |= ui
                .selectable_value(&mut enter.pickup_from, None, "none")
                .changed();
            for name in marker_names(markers) {
                let option = Some(name);
                let text = pickup_text(&option);
                changed |= ui
                    .selectable_value(&mut enter.pickup_from, option, text)
                    .changed();
            }
        })
        .response
        .on_hover_text(
            "Where its pickup starts: from there to the entry plays ahead of the exit point, \
             so that the entry lands on it",
        );
    ui.horizontal(|ui| {
        changed |= ms_field(
            ui,
            "Fade in",
            &mut enter.fade_in_ms,
            "How long it takes to fade in",
        );
    });
    changed |= engine_curve_combo(ui, "Fade in curve", &mut enter.fade_in_curve);
    changed
}

/// How a change of cue leaves this cue and enters it, how it plays as a stinger, and rules
/// for changes to particular cues.
fn cue_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, cue: &opentone_runtime::CueInfo) {
    let state = ctx.state;
    let edits = &mut ctx.edits;
    let this_cue = (edits.bank_id, edits.cue_id);
    ui.strong(format!("Cue: {}", cue.name));
    ui.small(
        "When a game changes cue (transition_to), the cue playing carries on to its exit \
         point, rings out for its tail and fades out, while the new cue comes in for its \
         pickup and enters on the exit point. Try it while playing: right-click a cue in the \
         bank list.",
    );
    let session_fade = state
        .session
        .as_ref()
        .map_or(100, |s| s.global_settings.fade_ms);

    let buses: Vec<String> = state
        .session
        .as_ref()
        .map(|s| s.buses.iter().map(|b| b.name.clone()).collect())
        .unwrap_or_default();
    if !buses.is_empty() {
        let mut selected_bus = cue.bus.clone();
        egui::ComboBox::from_label("Bus")
            .selected_text(&selected_bus)
            .show_ui(ui, |ui| {
                for name in &buses {
                    ui.selectable_value(&mut selected_bus, name.clone(), name);
                }
            });
        if selected_bus != cue.bus {
            edits.set_bus(selected_bus);
        }
        ui.separator();
    }

    let mut leave = cue.leave.clone();
    if leave_editor(ui, &mut leave, session_fade) {
        edits.set_leave(leave);
    }
    ui.separator();
    let mut enter = cue.enter.clone();
    if enter_editor(ui, &mut enter, &cue.markers) {
        edits.set_enter(enter);
    }

    ui.separator();
    let mut stinger = cue.stinger.clone();
    if stinger_editor(ui, &mut stinger) {
        edits.set_stinger(stinger);
    }
    ui.separator();
    let mut sfx = cue.sfx.clone();
    let (sfx_changed, audition) = sfx_editor(ui, &mut sfx);
    if sfx_changed {
        edits.set_sfx(sfx);
    }
    if audition {
        edits.audition_sfx();
    }
    ui.separator();
    rules_section(ui, ctx, cue, this_cue, session_fade);
}

/// Per-cue SFX playback settings (`max_instances`, voice stealing, cooldown, pitch/gain
/// scatter) plus a live "Audition SFX" button.
fn sfx_editor(ui: &mut egui::Ui, sfx: &mut opentone_runtime::SfxSettings) -> (bool, bool) {
    let mut changed = false;
    let mut audition = false;
    ui.horizontal(|ui| {
        ui.strong("As SFX");
        if ui
            .button("Audition SFX")
            .on_hover_text("Trigger this cue via play_sfx to hear scatter, takes, and voice limits")
            .clicked()
        {
            audition = true;
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label("Max instances");
        changed |= ui
            .add(egui::DragValue::new(&mut sfx.max_instances).range(0..=48))
            .labelled_by(label.id)
            .on_hover_text("0 = unlimited")
            .changed();
        let steal_text = |s: opentone_runtime::VoiceSteal| match s {
            opentone_runtime::VoiceSteal::Oldest => "Oldest",
            opentone_runtime::VoiceSteal::Quietest => "Quietest",
            opentone_runtime::VoiceSteal::Reject => "Reject",
        };
        egui::ComboBox::from_label("Steal")
            .selected_text(steal_text(sfx.steal))
            .show_ui(ui, |ui| {
                for option in [
                    opentone_runtime::VoiceSteal::Oldest,
                    opentone_runtime::VoiceSteal::Quietest,
                    opentone_runtime::VoiceSteal::Reject,
                ] {
                    if ui
                        .selectable_label(sfx.steal == option, steal_text(option))
                        .clicked()
                    {
                        sfx.steal = option;
                        changed = true;
                    }
                }
            });
    });
    ui.horizontal(|ui| {
        let label = ui.label("Cooldown");
        changed |= ui
            .add(
                egui::DragValue::new(&mut sfx.cooldown_ms)
                    .range(0..=60_000)
                    .suffix(" ms"),
            )
            .labelled_by(label.id)
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Pitch scatter");
        changed |= ui
            .add(
                egui::DragValue::new(&mut sfx.pitch_range_semitones.0)
                    .range(-24.0..=24.0)
                    .speed(0.1)
                    .suffix(" st"),
            )
            .changed();
        ui.label("to");
        changed |= ui
            .add(
                egui::DragValue::new(&mut sfx.pitch_range_semitones.1)
                    .range(-24.0..=24.0)
                    .speed(0.1)
                    .suffix(" st"),
            )
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Gain scatter");
        changed |= ui
            .add(
                egui::DragValue::new(&mut sfx.gain_range_db.0)
                    .range(-24.0..=12.0)
                    .speed(0.1)
                    .suffix(" dB"),
            )
            .changed();
        ui.label("to");
        changed |= ui
            .add(
                egui::DragValue::new(&mut sfx.gain_range_db.1)
                    .range(-24.0..=12.0)
                    .speed(0.1)
                    .suffix(" dB"),
            )
            .changed();
    });
    (changed, audition)
}

/// How the cue plays as a stinger: when it starts over the music, and how soon it may
/// play again.
fn stinger_editor(ui: &mut egui::Ui, stinger: &mut opentone_runtime::StingerSettings) -> bool {
    ui.strong("As a stinger");
    let mut changed = false;
    let start_text = |at: &StingerAt| match at {
        StingerAt::Now => "at once",
        StingerAt::NextMarker { .. } => "at the music's next marker",
        StingerAt::NextBeat => "on the music's next beat",
        StingerAt::NextBar => "on the music's next bar",
    };
    egui::ComboBox::from_label("Starts")
        .selected_text(start_text(&stinger.at))
        .show_ui(ui, |ui| {
            for option in [
                StingerAt::Now,
                StingerAt::NextMarker { named: None },
                StingerAt::NextBeat,
                StingerAt::NextBar,
            ] {
                let selected =
                    std::mem::discriminant(&option) == std::mem::discriminant(&stinger.at);
                if ui.selectable_label(selected, start_text(&option)).clicked() && !selected {
                    stinger.at = option;
                    changed = true;
                }
            }
        });
    if let StingerAt::NextMarker { named } = &mut stinger.at {
        ui.horizontal(|ui| changed |= marker_filter(ui, named, "named"));
    }
    ui.horizontal(|ui| {
        changed |= ms_field(
            ui,
            "Not again within",
            &mut stinger.not_within_ms,
            "A stinger of this cue asked for sooner after the last is not played",
        );
    });
    changed
}

/// The cue's rules for changes to particular cues: each editable and removable, and one
/// more for a cue that has none yet.
fn rules_section(
    ui: &mut egui::Ui,
    ctx: &mut CueCtx<'_>,
    cue: &opentone_runtime::CueInfo,
    this_cue: (u64, u64),
    session_fade: u32,
) {
    let state = ctx.state;
    ui.strong("Changes to particular cues");
    let others: Vec<(u64, u64)> = all_cues(state)
        .into_iter()
        .filter(|&key| key != this_cue)
        .collect();
    let mut remove = None;
    for (index, rule) in cue.rules.iter().enumerate() {
        let targets = cue_edits::rule_targets(&others, &cue.rules, index);
        ui.push_id(("rule", index), |ui| {
            let (edited, removed) =
                rule_editor(ui, state, cue, rule, &targets, &others, session_fade);
            if let Some(edited) = edited {
                ctx.edits.set_rule(index, edited);
            }
            if removed {
                remove = Some(index);
            }
            ui.separator();
        });
    }
    if let Some(index) = remove {
        ctx.edits.delete_rule(index);
    }
    let free = others
        .iter()
        .copied()
        .find(|key| !cue.rules.iter().any(|r| r.to == *key));
    if ui
        .add_enabled(free.is_some(), egui::Button::new("Add a rule"))
        .on_hover_text("Settings for changes from this cue to a particular cue")
        .clicked()
        && let Some(to) = free
    {
        ctx.edits.add_rule(to);
    }
}

/// One rule: the cue it is for (one of `targets`), its own ways of leaving and entering if
/// it has them, and a bridge (any of `others` but its target). Returns the rule as edited,
/// if it changed, and whether it was removed.
fn rule_editor(
    ui: &mut egui::Ui,
    state: &DawState,
    cue: &opentone_runtime::CueInfo,
    rule: &opentone_runtime::CueRule,
    targets: &[(u64, u64)],
    others: &[(u64, u64)],
    session_fade: u32,
) -> (Option<opentone_runtime::CueRule>, bool) {
    let mut edited = rule.clone();
    let mut changed = false;
    let mut removed = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_label("To")
            .selected_text(cue_label(state, edited.to))
            .show_ui(ui, |ui| {
                for &key in targets {
                    changed |= ui
                        .selectable_value(&mut edited.to, key, cue_label(state, key))
                        .changed();
                }
            });
        removed = ui
            .add(Icon::Close.button(ui, "Remove rule").small())
            .on_hover_text("Remove rule")
            .clicked();
    });
    // A bridge is a cue in between: never the target itself.
    if edited.bridge == Some(edited.to) {
        edited.bridge = others.iter().copied().find(|&k| k != edited.to);
    }
    let mut own_leave = edited.leave.is_some();
    if ui.checkbox(&mut own_leave, "Own way of leaving").changed() {
        edited.leave = own_leave.then(|| cue.leave.clone());
        changed = true;
    }
    if let Some(leave) = &mut edited.leave {
        ui.indent("leave", |ui| {
            changed |= leave_editor(ui, leave, session_fade)
        });
    }
    let target = state
        .banks
        .iter()
        .find(|b| b.id == edited.to.0)
        .and_then(|b| b.cue_infos.iter().find(|c| c.id == edited.to.1));
    let mut own_enter = edited.enter.is_some();
    if ui.checkbox(&mut own_enter, "Own way of entering").changed() {
        edited.enter = own_enter.then(|| target.map(|t| t.enter.clone()).unwrap_or_default());
        changed = true;
    }
    if let Some(enter) = &mut edited.enter {
        let markers = target.map(|t| t.markers.clone()).unwrap_or_default();
        ui.indent("enter", |ui| changed |= enter_editor(ui, enter, &markers));
    }
    let mut bridged = edited.bridge.is_some();
    if ui
        .checkbox(&mut bridged, "Through a bridge")
        .on_hover_text("A cue played in between, from its entry to its end")
        .changed()
    {
        edited.bridge = if bridged {
            others.iter().copied().find(|&k| k != edited.to)
        } else {
            None
        };
        changed = true;
    }
    if let Some(bridge) = &mut edited.bridge {
        egui::ComboBox::from_label("Bridge")
            .selected_text(cue_label(state, *bridge))
            .show_ui(ui, |ui| {
                for &key in others.iter().filter(|&&k| k != edited.to) {
                    changed |= ui
                        .selectable_value(bridge, key, cue_label(state, key))
                        .changed();
                }
            });
    }
    (changed.then_some(edited), removed)
}

/// A track's settings: whether its volume follows a parameter, and along what curve.
fn track_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, layer: &LayerInfo) {
    ui.strong(format!("Track: {}", layer.name));
    track_volume(ui, ctx, layer);
    ui.separator();
    effects_section(ui, ctx, layer);
}

/// Display names and ranges of an effect's settings, in the order of
/// [`EffectKind::setting_names`]: (label, unit, low, high, logarithmic).
fn setting_ranges(kind: &EffectKind) -> &'static [(&'static str, &'static str, f32, f32, bool)] {
    match kind {
        EffectKind::LowPass { .. } | EffectKind::HighPass { .. } => &[
            ("Cutoff", " Hz", 20.0, 20_000.0, true),
            ("Resonance (Q)", "", 0.1, 20.0, true),
        ],
        EffectKind::Eq3 { .. } => &[
            ("Low (200 Hz)", " dB", -24.0, 24.0, false),
            ("Mid", " dB", -24.0, 24.0, false),
            ("Mid frequency", " Hz", 20.0, 20_000.0, true),
            ("High (4 kHz)", " dB", -24.0, 24.0, false),
        ],
        EffectKind::Delay { .. } => &[
            ("Time", " ms", 1.0, 2000.0, false),
            ("Feedback", "", 0.0, 0.95, false),
            ("Mix", "", 0.0, 1.0, false),
        ],
        EffectKind::Reverb { .. } => &[
            ("Size", "", 0.0, 1.0, false),
            ("Damping", "", 0.0, 1.0, false),
            ("Mix", "", 0.0, 1.0, false),
        ],
    }
}

/// The track's effects: add, remove, reorder, switch off, and each setting either fixed or
/// following a parameter.
fn effects_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, layer: &LayerInfo) {
    let state = ctx.state;
    ui.strong("Effects");
    let mut effects = layer.effects.clone();
    let mut edited = Edited::default();
    let mut order: Option<(usize, EffectOrder)> = None;
    let count = effects.len();
    for (i, effect) in effects.iter_mut().enumerate() {
        ui.push_id(("effect", i), |ui| {
            if let Some(change) = effect_header(ui, effect, i, count, &mut edited) {
                order = Some((i, change));
            }
            effect_settings(ui, state, effect, &mut edited);
        });
    }
    match order {
        Some((i, EffectOrder::Remove)) => {
            effects.remove(i);
        }
        Some((i, EffectOrder::Up)) => effects.swap(i, i - 1),
        Some((i, EffectOrder::Down)) => effects.swap(i, i + 1),
        None => {}
    }
    edited.changed |= order.is_some();
    let mut added = None;
    egui::ComboBox::new(("add_effect", layer.id), "Add effect")
        .selected_text("Choose")
        .show_ui(ui, |ui| {
            for kind in EffectKind::all() {
                if ui.selectable_label(false, kind.name()).clicked() {
                    added = Some(kind);
                }
            }
        });
    if let Some(kind) = added {
        effects.push(Effect::new(kind));
        edited.changed = true;
    }
    if edited.changed {
        ctx.edits.set_effects(layer.id, effects, edited.continues);
    }
}

/// Whether a section's fields changed this frame, and whether by a drag already under way
/// (which continues the undo step the drag began).
#[derive(Default)]
struct Edited {
    changed: bool,
    continues: bool,
}

impl Edited {
    /// Take in a field's response.
    fn field(&mut self, response: &egui::Response) {
        if response.changed() {
            self.changed = true;
            self.continues |= response.dragged() && !response.drag_started();
        }
    }
}

/// A change to the order of a track's effects.
enum EffectOrder {
    Up,
    Down,
    Remove,
}

/// An effect's first row: switched on or off, moved up or down, removed.
fn effect_header(
    ui: &mut egui::Ui,
    effect: &mut Effect,
    i: usize,
    count: usize,
    edited: &mut Edited,
) -> Option<EffectOrder> {
    let mut order = None;
    ui.horizontal(|ui| {
        edited.changed |= ui
            .checkbox(&mut effect.enabled, effect.kind.name())
            .on_hover_text("Unticked, the sound passes through unchanged")
            .changed();
        let up = Icon::ArrowUp.button(ui, "Move effect up").small();
        if ui.add_enabled(i > 0, up).clicked() {
            order = Some(EffectOrder::Up);
        }
        let down = Icon::ArrowDown.button(ui, "Move effect down").small();
        if ui.add_enabled(i + 1 < count, down).clicked() {
            order = Some(EffectOrder::Down);
        }
        if ui
            .add(Icon::Delete.button(ui, "Remove effect").small())
            .clicked()
        {
            order = Some(EffectOrder::Remove);
        }
    });
    order
}

/// An effect's settings, each a slider or, ticked to follow a parameter, the parameter
/// and the values at its range's ends.
fn effect_settings(ui: &mut egui::Ui, state: &DawState, effect: &mut Effect, edited: &mut Edited) {
    let names = effect.kind.setting_names();
    let mut values = effect.kind.values();
    let mut values_changed = false;
    for (k, &(label, unit, lo, hi, log)) in setting_ranges(&effect.kind).iter().enumerate() {
        let setting = names[k];
        let mut follow_at = effect.follow.iter().position(|f| f.setting == setting);
        ui.horizontal(|ui| {
            let name = ui.label(label);
            let slider = egui::Slider::new(&mut values[k], lo..=hi)
                .logarithmic(log)
                .suffix(unit);
            let response = ui
                .add_enabled(follow_at.is_none(), slider)
                .labelled_by(name.id);
            values_changed |= response.changed();
            edited.field(&response);
            let mut follows = follow_at.is_some();
            if ui
                .checkbox(&mut follows, "follows")
                .on_hover_text("Set this from a parameter instead")
                .changed()
            {
                if follows {
                    let follow = cue_edits::new_follow(state, setting, values[k]);
                    effect.follow.push(follow);
                    follow_at = Some(effect.follow.len() - 1);
                } else if let Some(at) = follow_at.take() {
                    effect.follow.remove(at);
                }
                edited.changed = true;
            }
        });
        if let Some(at) = follow_at {
            let range = (lo, hi, log, unit);
            ui.indent(("follow", k), |ui| {
                follow_editor(ui, state, &mut effect.follow[at], values[k], range, edited)
            });
        }
    }
    if values_changed {
        effect.kind = effect.kind.with_values(values);
    }
}

/// A setting following a parameter: which parameter, and the setting's values at the
/// lowest and highest points of the curve (any points between are kept as they are).
/// `range` is the setting's (low, high, logarithmic, unit).
fn follow_editor(
    ui: &mut egui::Ui,
    state: &DawState,
    follow: &mut Follow,
    value: f32,
    (lo, hi, log, unit): (f32, f32, bool, &str),
    edited: &mut Edited,
) {
    ui.horizontal(|ui| {
        let label = ui.label("Parameter");
        let field = egui::TextEdit::singleline(&mut follow.parameter).desired_width(110.0);
        edited.changed |= ui.add(field).labelled_by(label.id).changed();
    });
    if follow.points.len() < 2 {
        // Too few points to have two ends: the setting held across the parameter's range.
        let (p_lo, p_hi) = cue_edits::parameter_range(state, &follow.parameter);
        let v = follow.value(p_lo).unwrap_or(value);
        follow.points = vec![(p_lo, v), (p_hi, v)];
    }
    let by_x = |i: &usize| follow.points[*i].0;
    let ends = (0..follow.points.len()).collect::<Vec<_>>();
    let low = ends
        .iter()
        .copied()
        .min_by(|a, b| by_x(a).total_cmp(&by_x(b)));
    let high = ends
        .iter()
        .copied()
        .max_by(|a, b| by_x(a).total_cmp(&by_x(b)));
    for (index, end) in [(low, "At min"), (high, "At max")] {
        let Some(point) = index.map(|i| &mut follow.points[i]) else {
            continue;
        };
        ui.horizontal(|ui| {
            let label = ui.label(format!("{end} ({:.2})", point.0));
            let slider = egui::Slider::new(&mut point.1, lo..=hi)
                .logarithmic(log)
                .suffix(unit);
            let response = ui.add(slider).labelled_by(label.id);
            edited.field(&response);
        });
    }
}

/// The track's volume following a parameter.
fn track_volume(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, layer: &LayerInfo) {
    let state = ctx.state;
    let edits = &mut ctx.edits;
    // The parameter's range, widened to take in every point.
    let range = |name: &str, points: &[(f32, f32)]| {
        points
            .iter()
            .fold(cue_edits::parameter_range(state, name), |(lo, hi), p| {
                (lo.min(p.0), hi.max(p.0))
            })
    };
    let mut follows = layer.volume_curve.is_some();
    if ui
        .checkbox(&mut follows, "Volume follows a parameter")
        .on_hover_text(
            "Fade the track in and out as a parameter moves: layers of intensity. The curve's \
             gain applies on top of the track's volume.",
        )
        .changed()
    {
        let curve = follows.then(|| cue_edits::new_volume_curve(state));
        edits.set_volume_curve(layer.id, curve, false);
        return;
    }
    let Some(curve) = &layer.volume_curve else {
        return;
    };
    ui.horizontal(|ui| {
        let label = ui.label("Parameter");
        let mut name = curve.parameter.clone();
        if ui
            .add(egui::TextEdit::singleline(&mut name).desired_width(120.0))
            .labelled_by(label.id)
            .changed()
        {
            let renamed = VolumeCurve::new(name, curve.points().iter().copied());
            edits.set_volume_curve(layer.id, Some(renamed), false);
        }
    });
    let (lo, hi) = range(&curve.parameter, curve.points());
    let now = edits.engine().parameter_now(&curve.parameter);
    if let Some(edit) = curve_editor(ui, curve.points(), (lo, hi), Some(now)) {
        let moved = VolumeCurve::new(curve.parameter.clone(), edit.points);
        edits.set_volume_curve(layer.id, Some(moved), edit.continues);
    }
    let gain = curve.gain(now);
    ui.small(if gain > 0.0 {
        format!("At {now:.3}: {:+.1} dB", 20.0 * gain.log10())
    } else {
        format!("At {now:.3}: silent")
    });
}

fn elements(state: &DawState) -> impl Iterator<Item = &ElementInfo> {
    state
        .current_cue()
        .into_iter()
        .flat_map(|cue| cue.layers.iter())
        .flat_map(|layer| layer.elements.iter())
}

fn clip_section(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    clip: &ClipInfo,
    sample_rate: u32,
) {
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
                .range(MIN_CLIP_GAIN_DB..=opentone_runtime::handle::MAX_CLIP_GAIN_DB)
                .speed(0.1)
                .fixed_decimals(1)
                .suffix(" dB"),
        );
        let dragging = crate::ui::drag::drag_under_way(ui);
        let mut send = |gain_db: f32| clip_edit::set_gain(engine, clip.id, gain_db, dragging);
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
    clip_trim_fields(ui, engine, clip, sample_rate);
}

/// The part of its file a clip plays, and its fades, in seconds.
fn clip_trim_fields(
    ui: &mut egui::Ui,
    engine: &mut AudioEngineHandle,
    clip: &ClipInfo,
    sample_rate: u32,
) {
    let rate = sample_rate.max(1) as f64;
    let seconds = |samples: u64| samples as f64 / rate;
    let field = |ui: &mut egui::Ui, name: &str, value: &mut f64, max: f64, hover: &str| {
        let label = ui.label(name);
        ui.add(
            egui::DragValue::new(value)
                .range(0.0..=max.max(0.0))
                // The maximum comes from rounded seconds and can fall a hair below the
                // stored value; clamping that would send an edit every frame.
                .clamp_existing_to_range(false)
                .speed(0.01)
                .max_decimals(3)
                .suffix(" s"),
        )
        .labelled_by(label.id)
        .on_hover_text(hover)
        .changed()
    };
    let file = seconds(clip.source_length_samples);
    let (mut start, mut length) = (
        seconds(clip.source_offset_samples),
        seconds(clip.length_samples),
    );
    let mut trimmed = false;
    ui.horizontal(|ui| {
        trimmed |= field(
            ui,
            "Start in file",
            &mut start,
            file,
            "Where in its file the clip starts",
        );
        trimmed |= field(
            ui,
            "Length",
            &mut length,
            file - start,
            "How much of the file it plays",
        );
    });
    if trimmed {
        clip_edit::set_trim_seconds(
            engine,
            clip,
            start,
            length,
            sample_rate,
            crate::ui::drag::drag_under_way(ui),
        );
    }
    let (mut fade_in, mut fade_out) = (
        seconds(clip.fade_in_samples),
        seconds(clip.fade_out_samples),
    );
    let mut faded = false;
    ui.horizontal(|ui| {
        let clip_length = seconds(clip.length_samples);
        faded |= field(
            ui,
            "Fade in",
            &mut fade_in,
            clip_length,
            "Fade from silence at its start",
        );
        faded |= field(
            ui,
            "Fade out",
            &mut fade_out,
            clip_length,
            "Fade to silence at its end",
        );
    });
    let mut curve = match clip.fade_curve {
        opentone_runtime::CrossfadeCurve::Linear => None,
        opentone_runtime::CrossfadeCurve::EqualPower => Some("EqualPower".to_string()),
    };
    faded |= curve_combo(ui, "Fade curve", &mut curve, false);
    if faded {
        let curve = opentone_runtime::CrossfadeCurve::from_name(
            curve.as_deref(),
            opentone_runtime::CrossfadeCurve::Linear,
        );
        let dragging = crate::ui::drag::drag_under_way(ui);
        clip_edit::set_fades_seconds(
            engine,
            clip.id,
            (fade_in, fade_out),
            curve,
            sample_rate,
            dragging,
        );
    }
}

fn element_section(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, element: &ElementInfo) {
    let state = ctx.state;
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
        let (bank_id, cue_id) = (ctx.edits.bank_id, ctx.edits.cue_id);
        let id = egui::Id::unique(("element_name", bank_id, cue_id, element.id));
        let (field, renamed) = name_field(ui, id, &element.name, 180.0);
        field.labelled_by(label.id);
        if let Some(new_name) = renamed {
            ctx.edits.rename_element(element.id, new_name);
        }
    });
    link_status(ui, ctx, element);
    timing_fields(ui, ctx, element);
    let mut element_type = element.element_type;
    egui::ComboBox::from_label("Type")
        .selected_text(element_type.name())
        .show_ui(ui, |ui| {
            for t in ElementType::all() {
                ui.selectable_value(&mut element_type, *t, t.name());
            }
        });
    if element_type != element.element_type {
        ctx.edits.set_element_type(element.id, element_type);
    }

    let kind = match element.element_type {
        ElementType::Crossfade => "Crossfade",
        ElementType::Conditional => "Conditional",
        ElementType::Random => {
            let mut spec = random_spec(element.behavior_params.as_ref()).unwrap_or_default();
            if random_editor(ui, &mut spec, &element.clips) {
                ctx.edits.set_behavior(element.id, random_params(&spec));
            }
            return;
        }
        _ => {
            ui.small(match element.element_type {
                ElementType::Sequential => "Plays the next clip on each pass and holds the last.",
                _ => "Plays the next clip on each pass, wrapping around.",
            });
            return;
        }
    };
    let mut mode = behavior_from_params(kind, element.behavior_params.as_ref());
    let changed = match &mut mode {
        ElementPlaybackMode::Crossfade(spec) => crossfade_editor(ui, spec),
        ElementPlaybackMode::Conditional(spec) => {
            let param = |name: &str| ctx.edits.engine().parameter(name);
            let default_parameter = cue_edits::default_parameter(state);
            conditional_editor(
                ui,
                spec,
                element,
                state.sample_rate,
                &default_parameter,
                &param,
            )
        }
        _ => false,
    };
    if changed {
        ctx.edits.set_behavior(element.id, behavior_params(&mode));
    }
}

/// Whether the element shares its contents with others, and a way to stop it.
fn link_status(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, element: &ElementInfo) {
    let state = ctx.state;
    let Some(link) = element.link else {
        return;
    };
    let others = state
        .session
        .iter()
        .flat_map(|s| s.banks.iter())
        .flat_map(|b| b.cue_infos.iter())
        .flat_map(|c| c.layers.iter())
        .flat_map(|l| l.elements.iter())
        .filter(|e| e.link == Some(link))
        .count()
        .saturating_sub(1);
    ui.horizontal(|ui| {
        ui.label(if others == 1 {
            "Linked with 1 other element".to_string()
        } else {
            format!("Linked with {others} other elements")
        })
        .on_hover_text(
            "Linked elements share their clips, type and behavior settings: an edit to one \
             changes all. Each keeps its own place, track and length.",
        );
        if ui
            .button("Unlink")
            .on_hover_text("Keep this element's contents as they are, edited on its own")
            .clicked()
        {
            ctx.edits.unlink_element(element.id);
        }
    });
}

/// How a Random element chooses: shuffle, how many recent clips to avoid, remembering, and
/// a weight per clip.
fn random_editor(ui: &mut egui::Ui, spec: &mut RandomSpec, clips: &[ClipInfo]) -> bool {
    let mut changed = false;
    ui.small("Plays a random clip on each pass.");
    changed |= ui
        .checkbox(&mut spec.shuffle, "Shuffle")
        .on_hover_text("Every clip plays once before any plays again")
        .changed();
    ui.horizontal(|ui| {
        let label = ui.label("Not the last");
        let mut n = spec.avoid_last.unwrap_or(1);
        if ui
            .add(egui::DragValue::new(&mut n).range(1..=8))
            .labelled_by(label.id)
            .on_hover_text("None of the last this many clips played is chosen again")
            .changed()
        {
            spec.avoid_last = (n != 1).then_some(n);
            changed = true;
        }
        ui.label("played");
    });
    changed |= ui
        .checkbox(&mut spec.remember, "Remember across plays")
        .on_hover_text(
            "The choice carries on from the last time the cue played (a stinger heard again, a \
             cue changed back to), rather than starting afresh",
        )
        .changed();
    if !clips.is_empty() {
        ui.label("Weights").on_hover_text(
            "How likely each clip is to be chosen, against the others: 2 is twice as likely as 1",
        );
        let mut weights: Vec<f32> = (0..clips.len())
            .map(|i| spec.weights.get(i).copied().unwrap_or(1.0))
            .collect();
        let mut edited = false;
        egui::Grid::new("random_weights").show(ui, |ui| {
            for (clip, weight) in clips.iter().zip(weights.iter_mut()) {
                let label = ui.label(&clip.name);
                edited |= ui
                    .add(
                        egui::DragValue::new(weight)
                            .range(0.0..=100.0)
                            .speed(0.05)
                            .max_decimals(2),
                    )
                    .labelled_by(label.id)
                    .changed();
                ui.end_row();
            }
        });
        if edited {
            spec.weights = if weights.iter().all(|&w| w == 1.0) {
                Vec::new()
            } else {
                weights
            };
            changed = true;
        }
    }
    changed
}

fn crossfade_editor(ui: &mut egui::Ui, spec: &mut CrossfadeSpec) -> bool {
    curve_combo(ui, "Curve", &mut spec.curve, false)
}

/// A choice of crossfade curve, stored by name in `curve` (none: Equal power if
/// `equal_power_by_default`, else Linear). Returns whether it changed.
fn curve_combo(
    ui: &mut egui::Ui,
    label: &str,
    curve: &mut Option<String>,
    equal_power_by_default: bool,
) -> bool {
    let equal_power = match curve.as_deref() {
        Some("EqualPower") => true,
        Some("Linear") => false,
        _ => equal_power_by_default,
    };
    let mut choice = equal_power;
    egui::ComboBox::from_label(label)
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
    *curve = Some(if choice { "EqualPower" } else { "Linear" }.to_string());
    true
}

/// How a Conditional element moves to another clip when its rules choose differently:
/// when parameter changes are heard, and the crossfade. Returns whether it changed.
fn switch_editor(ui: &mut egui::Ui, switch: &mut SwitchSpec) -> bool {
    let mut changed = false;
    let next_pass = switch.on == Some(SwitchOn::NextPass);
    let mut choice = next_pass;
    egui::ComboBox::from_label("Parameter changes")
        .selected_text(if choice {
            "at the next pass"
        } else {
            "heard at once"
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut choice, false, "heard at once")
                .on_hover_text("Crossfades to the clip the rules choose as soon as they change");
            ui.selectable_value(&mut choice, true, "at the next pass")
                .on_hover_text(
                    "Rules read the parameters as each pass starts, so a change is heard \
                     when the element next starts or loops",
                );
        });
    if choice != next_pass {
        switch.on = Some(if choice {
            SwitchOn::NextPass
        } else {
            SwitchOn::Now
        });
        changed = true;
    }
    ui.horizontal(|ui| {
        let label = ui.label("Switch fade");
        let mut ms = switch.fade_ms.unwrap_or(DEFAULT_SWITCH_FADE_MS);
        if ui
            .add(
                egui::DragValue::new(&mut ms)
                    .range(0..=10_000)
                    .speed(1.0)
                    .suffix(" ms"),
            )
            .labelled_by(label.id)
            .on_hover_text("How long a change of clip within a pass takes to fade across (0 cuts)")
            .changed()
        {
            switch.fade_ms = Some(ms);
            changed = true;
        }
    });
    changed |= curve_combo(ui, "Switch curve", &mut switch.curve, true);
    changed
}

/// The rules of a Conditional element, each marked with how it stands with the parameters'
/// values now (`param` gives them).
fn conditional_editor(
    ui: &mut egui::Ui,
    spec: &mut ConditionalSpec,
    element: &ElementInfo,
    sample_rate: u32,
    default_parameter: &str,
    param: &dyn Fn(&str) -> f32,
) -> bool {
    let mut changed = false;
    // Judged as playback would judge them (the engine's own reading of the rules).
    let (standings, fallback) = behavior_params(&ElementPlaybackMode::Conditional(spec.clone()))
        .map(|params| CompiledConditional::from_params(&params))
        .map_or((Vec::new(), FallbackStanding::Plays), |rules| {
            rules.standings(param, element.clips.len())
        });
    let clip_label = |index: u32| match element.clips.get(index as usize) {
        Some(clip) => format!("{}: {}", index + 1, clip.name),
        None => format!("{}: (no clip)", index + 1),
    };
    let clip_count = element.clips.len() as u32;

    changed |= strategy_choice(ui, &mut spec.strategy);
    changed |= fallback_editor(
        ui,
        &mut spec.default_clip,
        fallback,
        clip_count,
        &clip_label,
    );
    changed |= switch_editor(ui, &mut spec.switch);

    ui.separator();
    let context = RuleContext {
        strategy: spec.strategy.clone(),
        clip_count,
        clip_label: &clip_label,
        sample_rate,
        default_parameter,
        param,
    };
    let mut remove = None;
    for (index, rule) in spec.rules.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let standing = standings.get(index).copied();
            let (edited, removed) = rule_row(ui, index, rule, standing, &context);
            changed |= edited;
            if removed {
                remove = Some(index);
            }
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

/// How a Conditional element combines the rules that hold.
fn strategy_choice(ui: &mut egui::Ui, strategy: &mut ConditionStrategy) -> bool {
    let name = |s: &ConditionStrategy| match s {
        ConditionStrategy::FirstMatch => "First match",
        ConditionStrategy::Weighted => "Weighted mix",
        ConditionStrategy::AllPass => "Equal mix",
    };
    let mut changed = false;
    egui::ComboBox::from_label("Strategy")
        .selected_text(name(strategy))
        .show_ui(ui, |ui| {
            for (option, hint) in [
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
                let selected = name(strategy) == name(&option);
                if ui
                    .selectable_label(selected, name(&option))
                    .on_hover_text(hint)
                    .clicked()
                    && !selected
                {
                    *strategy = option;
                    changed = true;
                }
            }
        });
    changed
}

/// The clip played when no rule holds, and whether it plays with the values now.
fn fallback_editor(
    ui: &mut egui::Ui,
    default_clip: &mut Option<u32>,
    fallback: FallbackStanding,
    clip_count: u32,
    clip_label: &dyn Fn(u32) -> String,
) -> bool {
    let mut chosen = *default_clip;
    egui::ComboBox::from_label("Otherwise")
        .selected_text(chosen.map_or("First clip".to_string(), clip_label))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, None, "First clip");
            for index in 0..clip_count {
                ui.selectable_value(&mut chosen, Some(index), clip_label(index));
            }
        })
        .response
        .on_hover_text("The clip played when no rule holds");
    let (text, hover, color) = match fallback {
        FallbackStanding::Plays => (
            "Otherwise plays now",
            "No rule holds with these values",
            PLAYS_COLOR,
        ),
        FallbackStanding::Unused => (
            "Otherwise: not now",
            "A rule plays instead",
            ui.visuals().weak_text_color(),
        ),
        FallbackStanding::DecidedInPlay => (
            "Otherwise plays unless a rule decided in play holds",
            "Rules that depend on the playhead, the pass or chance are decided as it plays",
            IN_PLAY_COLOR,
        ),
    };
    ui.label(egui::RichText::new(text).small().color(color))
        .on_hover_text(hover);
    let changed = chosen != *default_clip;
    *default_clip = chosen;
    changed
}

/// What every rule of a Conditional element is edited with.
struct RuleContext<'a> {
    strategy: ConditionStrategy,
    clip_count: u32,
    clip_label: &'a dyn Fn(u32) -> String,
    sample_rate: u32,
    /// The parameter a rule made to compare one reads until changed.
    default_parameter: &'a str,
    param: &'a dyn Fn(&str) -> f32,
}

/// One rule: how it stands now, its condition, the clip it plays, and its priority (first
/// match) or weight (weighted mix). Returns whether it changed and whether it was removed.
fn rule_row(
    ui: &mut egui::Ui,
    index: usize,
    rule: &mut ConditionRule,
    standing: Option<RuleStanding>,
    context: &RuleContext<'_>,
) -> (bool, bool) {
    let mut changed = false;
    let mut removed = false;
    ui.horizontal(|ui| {
        ui.label(format!("Rule {}", index + 1));
        if let Some(standing) = standing {
            standing_label(ui, standing, &rule.predicate, context.param);
        }
        removed = ui
            .add(Icon::Close.button(ui, "Remove rule").small())
            .on_hover_text("Remove rule")
            .clicked();
    });
    changed |= predicate_editor(ui, &mut rule.predicate, context);
    let mut target = rule.target_clip;
    egui::ComboBox::from_label("plays")
        .selected_text((context.clip_label)(target))
        .show_ui(ui, |ui| {
            for clip in 0..context.clip_count.max(target + 1) {
                ui.selectable_value(&mut target, clip, (context.clip_label)(clip));
            }
        });
    if target != rule.target_clip {
        rule.target_clip = target;
        changed = true;
    }
    ui.horizontal(|ui| match context.strategy {
        ConditionStrategy::FirstMatch => {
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
        ConditionStrategy::Weighted => {
            let mut weight = rule.weight.unwrap_or(1.0);
            ui.label("Weight");
            let field = egui::DragValue::new(&mut weight)
                .range(0.0..=100.0)
                .speed(0.01);
            if ui.add(field).changed() {
                rule.weight = Some(weight);
                changed = true;
            }
        }
        ConditionStrategy::AllPass => {}
    });
    (changed, removed)
}

/// Colour of a rule or fallback that plays with the values now.
const PLAYS_COLOR: egui::Color32 = egui::Color32::from_rgb(110, 200, 120);
/// Colour of one decided as the element plays.
const IN_PLAY_COLOR: egui::Color32 = egui::Color32::from_rgb(120, 170, 230);

/// A rule's standing, in a word or two, with what it hangs on in its hover text.
fn standing_label(
    ui: &mut egui::Ui,
    standing: RuleStanding,
    predicate: &ConditionPredicate,
    param: &dyn Fn(&str) -> f32,
) {
    let weak = ui.visuals().weak_text_color();
    let (text, color, hover) = match standing {
        RuleStanding::Plays => ("plays now", PLAYS_COLOR, "It holds, and its clip plays"),
        RuleStanding::PlaysUnlessEarlier => (
            "plays unless an earlier rule holds",
            PLAYS_COLOR,
            "It holds; a rule tried before it is decided as the element plays",
        ),
        RuleStanding::Outranked => (
            "holds, not played",
            weak,
            "It holds, but a rule tried before it plays (or the mix is full)",
        ),
        RuleStanding::Unreached => (
            "never reached",
            weak,
            "A rule tried before it always holds, so it is never tried",
        ),
        RuleStanding::Fails => ("does not hold", weak, "It does not hold with these values"),
        RuleStanding::DecidedInPlay => (
            "decided in play",
            IN_PLAY_COLOR,
            "It depends on the playhead, the pass or chance",
        ),
        RuleStanding::NoClip => (
            "no such clip",
            ui.visuals().error_fg_color,
            "The clip it plays does not exist",
        ),
    };
    let hover = match predicate {
        ConditionPredicate::ExternalParamCmp { key, .. } if !key.is_empty() => {
            format!("{hover}. {key} is {:.2} now.", param(key))
        }
        _ => format!("{hover}."),
    };
    ui.label(egui::RichText::new(text).small().color(color))
        .on_hover_text(hover);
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

/// A rule's condition: what kind (each made with starting values when chosen), and its
/// fields.
fn predicate_editor(
    ui: &mut egui::Ui,
    predicate: &mut ConditionPredicate,
    context: &RuleContext<'_>,
) -> bool {
    let mut changed = predicate_kind_choice(ui, predicate, context);
    ui.horizontal(|ui| {
        changed |= match predicate {
            ConditionPredicate::Always => false,
            ConditionPredicate::PlayheadRange { start, end } => {
                playhead_range_fields(ui, start, end, context.sample_rate)
            }
            ConditionPredicate::LoopCountModulo { modulo, equals } => {
                pass_fields(ui, modulo, equals)
            }
            ConditionPredicate::RandomChance { probability } => chance_field(ui, probability),
            ConditionPredicate::ExternalParamCmp { key, op, value } => {
                parameter_fields(ui, key, op, value)
            }
        };
    });
    changed
}

/// The kind of condition. One newly chosen starts as: the first second of the cue, every
/// other pass, an even chance, or the session's first parameter above 0.5.
fn predicate_kind_choice(
    ui: &mut egui::Ui,
    predicate: &mut ConditionPredicate,
    context: &RuleContext<'_>,
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_label("when")
        .selected_text(predicate_kind(predicate))
        .show_ui(ui, |ui| {
            let templates = [
                ConditionPredicate::Always,
                ConditionPredicate::PlayheadRange {
                    start: 0,
                    end: context.sample_rate as u64,
                },
                ConditionPredicate::LoopCountModulo {
                    modulo: 2,
                    equals: 0,
                },
                ConditionPredicate::RandomChance { probability: 0.5 },
                ConditionPredicate::ExternalParamCmp {
                    key: context.default_parameter.to_string(),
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
    changed
}

/// A playhead range, stored in samples on the cue's timeline and edited in seconds.
fn playhead_range_fields(
    ui: &mut egui::Ui,
    start: &mut u64,
    end: &mut u64,
    sample_rate: u32,
) -> bool {
    let rate = sample_rate.max(1) as f64;
    let (mut from, mut to) = (*start as f64 / rate, *end as f64 / rate);
    let seconds = |value| {
        egui::DragValue::new(value)
            .range(0.0..=f64::MAX)
            .speed(0.01)
            .fixed_decimals(3)
            .suffix(" s")
    };
    ui.label("from");
    let from_changed = ui.add(seconds(&mut from)).changed();
    ui.label("to");
    let to_changed = ui.add(seconds(&mut to)).changed();
    if from_changed || to_changed {
        *start = (from * rate).round() as u64;
        *end = (to * rate).round() as u64;
    }
    from_changed || to_changed
}

/// Every `modulo`th pass, on pass `equals` of them (counted from 0).
fn pass_fields(ui: &mut egui::Ui, modulo: &mut u32, equals: &mut u32) -> bool {
    ui.label("every");
    let mut changed = ui
        .add(egui::DragValue::new(modulo).range(1..=1024).speed(0.1))
        .changed();
    ui.label("passes, on pass");
    let last = modulo.saturating_sub(1);
    *equals = (*equals).min(last);
    changed |= ui
        .add(egui::DragValue::new(equals).range(0..=last).speed(0.1))
        .on_hover_text("Passes count from 0")
        .changed();
    changed
}

/// A chance, edited in percent, drawn once per pass.
fn chance_field(ui: &mut egui::Ui, probability: &mut f32) -> bool {
    let mut percent = *probability * 100.0;
    let field = egui::DragValue::new(&mut percent)
        .range(0.0..=100.0)
        .speed(0.5)
        .fixed_decimals(0)
        .suffix(" %");
    let changed = ui.add(field).on_hover_text("Drawn once per pass").changed();
    if changed {
        *probability = percent / 100.0;
    }
    changed
}

/// A parameter compared with a value. The operators read as the jump regions' do.
fn parameter_fields(ui: &mut egui::Ui, key: &mut String, op: &mut CmpOp, value: &mut f32) -> bool {
    let mut changed = ui
        .add(egui::TextEdit::singleline(key).desired_width(90.0))
        .on_hover_text("Name of the engine parameter")
        .changed();
    let text = |op: CmpOp| op_text(ParamOp::from(op));
    egui::ComboBox::from_id_salt("op")
        .width(36.0)
        .selected_text(text(*op))
        .show_ui(ui, |ui| {
            for candidate in [
                CmpOp::Lt,
                CmpOp::Le,
                CmpOp::Eq,
                CmpOp::Ge,
                CmpOp::Gt,
                CmpOp::Ne,
            ] {
                changed |= ui
                    .selectable_value(op, candidate, text(candidate))
                    .changed();
            }
        });
    changed |= ui.add(egui::DragValue::new(value).speed(0.01)).changed();
    changed
}

/// The engine parameters the session defines or its rules read. Each has a value to try the
/// rules with (a game sets these at run time; here they are set by hand and saved with the
/// project) and a definition: the value it starts at and the range it is kept in.
fn parameters_section(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, state: &DawState) {
    let Some(session) = &state.session else {
        return;
    };
    if session.parameters.is_empty() {
        return;
    }
    ui.separator();
    ui.strong("Parameters");
    ui.small(
        "Values to try the rules with, saved with the project. A game starts each parameter \
         at its default and sets it within its range.",
    );
    for parameter in &session.parameters {
        ui.push_id(&parameter.name, |ui| parameter_row(ui, engine, parameter));
    }
}

fn parameter_row(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, parameter: &ParameterInfo) {
    let name = &parameter.name;
    let def = parameter.definition;
    // Drag speed: a 200-point drag crosses the range.
    let speed = def.map_or(0.01, |d| ((d.max - d.min) / 200.0).max(0.001) as f64);
    ui.horizontal(|ui| {
        let label = ui.label(egui::RichText::new(name).strong());
        let mut value = parameter.value;
        // With a range, a slider across it; without one, a number field taking any value.
        let response = match def {
            Some(def) if def.max > def.min => ui.add(
                egui::Slider::new(&mut value, def.min..=def.max)
                    .clamping(egui::SliderClamping::Always)
                    .max_decimals(3),
            ),
            _ => {
                let mut field = egui::DragValue::new(&mut value).speed(speed);
                if let Some(def) = def {
                    field = field.range(def.min..=def.max);
                }
                ui.add(field)
            }
        };
        if response
            .labelled_by(label.id)
            .on_hover_text("The value the rules read now")
            .changed()
        {
            engine.set_parameter(name, value);
        }
        // While it glides, where the music has got to on its way to the value set.
        let now = engine.parameter_now(name);
        if now != parameter.value {
            ui.small(format!("now {now:.3}"))
                .on_hover_text("The value the music reads, on its way to the one set");
        }
        if parameter.is_set
            && ui
                .small_button("Reset")
                .on_hover_text("Back to the default, as in a game that never sets it")
                .clicked()
        {
            engine.reset_parameter(name);
        }
    });
    labels_editor(ui, engine, parameter);
    ui.indent("definition", |ui| {
        if !parameter.is_read {
            ui.small("Nothing reads it.");
        }
        let Some(def) = def else {
            ui.horizontal(|ui| {
                ui.small("Starts at 0; any value.");
                if ui
                    .small_button("Define")
                    .on_hover_text("Give it a default and a range")
                    .clicked()
                {
                    let first = parameters::first_definition(parameter);
                    parameters::define(engine, name, Some(first), false);
                }
            });
            return;
        };
        let (mut default, mut min, mut max) = (def.default, def.min, def.max);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("default");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut default)
                        .range(def.min..=def.max)
                        .speed(speed),
                )
                .on_hover_text("The value until the game sets it")
                .changed();
        });
        ui.horizontal(|ui| {
            // Each end pushes the other along rather than crossing it.
            ui.label("range");
            if ui
                .add(egui::DragValue::new(&mut min).speed(speed))
                .on_hover_text("Lowest value")
                .changed()
            {
                (min, max) = parameters::push_range(min, max, true);
                changed = true;
            }
            ui.label("to");
            if ui
                .add(egui::DragValue::new(&mut max).speed(speed))
                .on_hover_text("Highest value")
                .changed()
            {
                (min, max) = parameters::push_range(min, max, false);
                changed = true;
            }
            if ui
                .add(Icon::Delete.button(ui, "Remove definition").small())
                .on_hover_text("Remove the definition: it starts at 0 and takes any value")
                .clicked()
            {
                parameters::define(engine, name, None, false);
            }
        });
        let (mut rise, mut fall) = (def.rise, def.fall);
        ui.horizontal(|ui| {
            let up = ui.label("speed up");
            changed |= ui
                .add(speed_field(&mut rise))
                .labelled_by(up.id)
                .on_hover_text(
                    "How fast the music follows a higher value set, in units per second \
                     (0: at once)",
                )
                .changed();
            let down = ui.label("down");
            changed |= ui
                .add(speed_field(&mut fall))
                .labelled_by(down.id)
                .on_hover_text(
                    "How fast the music follows a lower value set, in units per second \
                     (0: at once)",
                )
                .changed();
        });
        if def.glides() {
            ui.small(
                "On its way the music passes through every value in between, so rules on \
                 those values hold for a moment.",
            );
        }
        if changed {
            let definition = ParameterDef::new(default, min, max).with_speed(rise, fall);
            parameters::define(
                engine,
                name,
                Some(definition),
                crate::ui::drag::drag_under_way(ui),
            );
        }
    });
}

/// A parameter's labelled values (what a game may set it to by name), editable, with a
/// choice that sets the value by label to try it.
fn labels_editor(ui: &mut egui::Ui, engine: &mut AudioEngineHandle, parameter: &ParameterInfo) {
    let name = &parameter.name;
    ui.indent("labels", |ui| {
        let mut labels = parameter.labels.clone();
        let mut changed = false;
        let mut remove = None;
        for (index, (label, value)) in labels.iter_mut().enumerate() {
            ui.push_id(("label", index), |ui| {
                ui.horizontal(|ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(label).desired_width(70.0))
                        .on_hover_text("A name a game may set the parameter by")
                        .changed();
                    ui.label("=");
                    changed |= ui
                        .add(egui::DragValue::new(value).speed(0.01))
                        .on_hover_text("The value it stands for")
                        .changed();
                    if ui
                        .add(Icon::Close.button(ui, "Remove label").small())
                        .on_hover_text("Remove label")
                        .clicked()
                    {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            labels.remove(index);
            changed = true;
        }
        ui.horizontal(|ui| {
            if ui
                .small_button("Add a label")
                .on_hover_text("Name a value, for the game to set the parameter by name")
                .clicked()
            {
                let label = parameters::new_label(parameter, &labels);
                labels.push(label);
                changed = true;
            }
            if !parameter.labels.is_empty() {
                let current = parameter
                    .labels
                    .iter()
                    .find(|(_, v)| *v == parameter.value)
                    .map_or("(between labels)".to_string(), |(l, _)| l.clone());
                egui::ComboBox::from_label("Set to")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (label, _) in &parameter.labels {
                            if ui.selectable_label(false, label).clicked() {
                                engine.set_parameter_label(name, label);
                            }
                        }
                    });
            }
        });
        if changed {
            parameters::set_labels(engine, name, labels, crate::ui::drag::drag_under_way(ui));
        }
    });
}

/// A field for a parameter speed in units per second, 0 or more.
fn speed_field(value: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0.0..=f32::MAX)
        .speed(0.01)
        .max_decimals(3)
        .suffix("/s")
}

/// The element's start and length in seconds, editable. Dragging a field moves the element
/// continuously, as one undo step.
fn timing_fields(ui: &mut egui::Ui, ctx: &mut CueCtx<'_>, element: &ElementInfo) {
    let state = ctx.state;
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
                        // An element made elsewhere may be shorter than the minimum; only
                        // an edit lengthens it.
                        .clamp_existing_to_range(false)
                        .speed(0.01)
                        .max_decimals(3)
                        .suffix(" s"),
                )
                .labelled_by(label.id)
                .changed();
        }
    });
    if changed {
        ctx.edits
            .set_element_timing(element, start, length, state.sample_rate);
    }
}
