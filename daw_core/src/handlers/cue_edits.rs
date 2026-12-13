//! Edits to the cue on show and what is in it (its markers, jumps, transitions, tracks and
//! elements), as the inspector makes them. Each builds the engine message, so the panels
//! only say what changed.

use opentone_runtime::{
    AudioEngineHandle, BankId, CueId, CueRule, Effect, ElementInfo, ElementType, EngineMessage,
    Enter, Follow, Jump, Leave, ParamCondition, StingerSettings, TempoMarker, VolumeCurve,
};
use serde_json::Value;

use crate::state::DawState;

/// Shortest an element may be made, in seconds.
pub const MIN_ELEMENT_SECONDS: f64 = 0.01;

/// The parameter a new rule, curve or follow reads until it is changed: the first the
/// session knows, else "intensity".
pub fn default_parameter(state: &DawState) -> String {
    state
        .session
        .as_ref()
        .and_then(|s| s.parameters.first())
        .map_or("intensity".to_string(), |p| p.name.clone())
}

/// Trigger the currently selected cue as an SFX so designers can repeatedly audition random
/// takes, pitch/gain scatter, cooldown, and polyphony limits live.
pub fn audition_sfx(
    state: &DawState,
    engine: &mut AudioEngineHandle,
) -> Option<opentone_runtime::VoiceId> {
    let (bank_id, cue_id) = (state.current_bank_id?, state.current_cue_id?);
    engine.play_sfx(bank_id, cue_id, opentone_runtime::PlayOptions::default())
}

/// The range a parameter is kept in; 0 to 1 for one without a definition.
pub fn parameter_range(state: &DawState, name: &str) -> (f32, f32) {
    state
        .session
        .as_ref()
        .and_then(|s| s.parameters.iter().find(|p| p.name == name))
        .and_then(|p| p.definition)
        .map_or((0.0, 1.0), |d| (d.min, d.max))
}

/// The condition a jump region is given when it stops jumping always.
pub fn new_jump_condition(state: &DawState) -> ParamCondition {
    ParamCondition {
        key: default_parameter(state),
        op: opentone_runtime::CmpOp::Lt,
        value: 1.0,
    }
}

/// The curve a track's volume follows when it starts to: the default parameter, rising
/// from silence across its range.
pub fn new_volume_curve(state: &DawState) -> VolumeCurve {
    let name = default_parameter(state);
    let (lo, hi) = parameter_range(state, &name);
    VolumeCurve::new(name, [(lo, f32::NEG_INFINITY), (hi, 0.0)])
}

/// What makes an effect's `setting` follow a parameter, holding `value` across the default
/// parameter's range until its ends are moved.
pub fn new_follow(state: &DawState, setting: &str, value: f32) -> Follow {
    let parameter = default_parameter(state);
    let (lo, hi) = parameter_range(state, &parameter);
    Follow {
        setting: setting.to_string(),
        parameter,
        points: vec![(lo, value), (hi, value)],
    }
}

/// The cues (of `others`, as `(bank, cue)`) the rule at `index` of `rules` may be for: its
/// own, and any no other rule is for. The engine takes a cue's first rule, so a second
/// for the same cue would never apply.
pub fn rule_targets(
    others: &[(BankId, CueId)],
    rules: &[CueRule],
    index: usize,
) -> Vec<(BankId, CueId)> {
    others
        .iter()
        .copied()
        .filter(|&key| {
            rules.get(index).is_some_and(|r| r.to == key)
                || !rules
                    .iter()
                    .enumerate()
                    .any(|(i, r)| i != index && r.to == key)
        })
        .collect()
}

/// An element's place given as a start and a length in seconds, at `rate`: in samples,
/// never shorter than [`MIN_ELEMENT_SECONDS`].
pub fn element_span(start_seconds: f64, length_seconds: f64, rate: u32) -> (u64, u64) {
    let rate = rate.max(1) as f64;
    let start = (start_seconds.max(0.0) * rate).round() as u64;
    let length = length_seconds.max(MIN_ELEMENT_SECONDS) * rate;
    (start, (length.round() as u64).max(1))
}

/// A track's mixer strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerMix {
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
}

/// The cue edits go to, and the engine that makes them.
pub struct CueEdits<'a> {
    engine: &'a mut AudioEngineHandle,
    pub bank_id: BankId,
    pub cue_id: CueId,
    /// Edits carry on a drag of a field under way since an earlier frame.
    during_drag: bool,
}

impl<'a> CueEdits<'a> {
    pub fn new(engine: &'a mut AudioEngineHandle, bank_id: BankId, cue_id: CueId) -> Self {
        Self {
            engine,
            bank_id,
            cue_id,
            during_drag: false,
        }
    }

    /// The edits made from here on carry on a drag of a field that `dragging` says is under
    /// way, as one undo step with the drag's earlier edits.
    pub fn during_drag(mut self, dragging: bool) -> Self {
        self.during_drag = dragging;
        self
    }

    /// The engine, to read from (parameter values, what plays).
    pub fn engine(&self) -> &AudioEngineHandle {
        self.engine
    }

    /// Send `message`; with `continues`, as part of the undo step before it (a field being
    /// dragged).
    fn send(&mut self, message: EngineMessage, continues: bool) {
        if continues || self.during_drag {
            self.engine.continue_undo_step();
        }
        self.engine.send(message);
    }

    pub fn set_marker(&mut self, marker_id: u64, name: String, position: u64) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetMarker {
                bank_id,
                cue_id,
                marker_id,
                name,
                position,
            },
            false,
        );
    }

    pub fn set_tempo_marker(&mut self, tempo: TempoMarker, continues: bool) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetTempoMarker {
                bank_id,
                cue_id,
                tempo,
            },
            continues,
        );
    }

    pub fn set_jump(&mut self, jump: Jump) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetJump {
                bank_id,
                cue_id,
                jump,
            },
            false,
        );
    }

    pub fn set_leave(&mut self, leave: Leave) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueLeave {
                bank_id,
                cue_id,
                leave,
            },
            false,
        );
    }

    pub fn set_enter(&mut self, enter: Enter) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueEnter {
                bank_id,
                cue_id,
                enter,
            },
            false,
        );
    }

    pub fn set_stinger(&mut self, stinger: StingerSettings) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueStinger {
                bank_id,
                cue_id,
                stinger,
            },
            false,
        );
    }

    /// Update per-cue SFX playback settings (`max_instances`, stealing, cooldown, pitch/gain
    /// scatter).
    pub fn set_sfx(&mut self, sfx: opentone_runtime::SfxSettings) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueSfx {
                bank_id,
                cue_id,
                sfx,
            },
            false,
        );
    }

    /// Trigger this cue once through `play_sfx` so the composer can audition random takes,
    /// pitch/gain scatter, cooldown, and polyphony limits live.
    pub fn audition_sfx(&mut self) -> Option<opentone_runtime::VoiceId> {
        self.engine.play_sfx(
            self.bank_id,
            self.cue_id,
            opentone_runtime::PlayOptions::default(),
        )
    }

    /// Assign this cue to mixer bus `bus` (by name).
    pub fn set_bus(&mut self, bus: String) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueBus {
                bank_id,
                cue_id,
                bus,
            },
            false,
        );
    }

    /// Replace the cue's rule at `index`.
    pub fn set_rule(&mut self, index: usize, rule: CueRule) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetCueRule {
                bank_id,
                cue_id,
                index,
                rule,
            },
            false,
        );
    }

    pub fn delete_rule(&mut self, index: usize) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::DeleteCueRule {
                bank_id,
                cue_id,
                index,
            },
            false,
        );
    }

    /// Add a rule for changes to the cue `to`, as `(bank, cue)`.
    pub fn add_rule(&mut self, to: (BankId, CueId)) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::AddCueRule {
                bank_id,
                cue_id,
                to,
            },
            false,
        );
    }

    pub fn set_effects(&mut self, layer_id: u64, effects: Vec<Effect>, continues: bool) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetLayerEffects {
                bank_id,
                cue_id,
                layer_id,
                effects,
            },
            continues,
        );
    }

    /// Make the track's volume follow `curve`, or stop following one.
    pub fn set_volume_curve(&mut self, layer_id: u64, curve: Option<VolumeCurve>, continues: bool) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetLayerVolumeCurve {
                bank_id,
                cue_id,
                layer_id,
                curve,
            },
            continues,
        );
    }

    pub fn rename_layer(&mut self, layer_id: u64, new_name: String) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::RenameLayer {
                bank_id,
                cue_id,
                layer_id,
                new_name,
            },
            false,
        );
    }

    /// Set a track's mixer strip.
    pub fn set_layer_mix(&mut self, layer_id: u64, mix: LayerMix) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        let LayerMix {
            volume,
            pan,
            mute,
            solo,
        } = mix;
        self.send(
            EngineMessage::SetLayerMix {
                bank_id,
                cue_id,
                layer_id,
                volume,
                pan,
                mute,
                solo,
            },
            false,
        );
    }

    pub fn delete_marker(&mut self, marker_id: u64) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        let message = EngineMessage::DeleteMarker {
            bank_id,
            cue_id,
            marker_id,
        };
        self.send(message, false);
    }

    pub fn delete_tempo_marker(&mut self, tempo_id: u64) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        let message = EngineMessage::DeleteTempoMarker {
            bank_id,
            cue_id,
            tempo_id,
        };
        self.send(message, false);
    }

    pub fn delete_jump(&mut self, jump_id: u64) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        let message = EngineMessage::DeleteJump {
            bank_id,
            cue_id,
            jump_id,
        };
        self.send(message, false);
    }

    pub fn rename_element(&mut self, element_id: u64, new_name: String) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::RenameElementInCue {
                bank_id,
                cue_id,
                element_id,
                new_name,
            },
            false,
        );
    }

    pub fn set_element_type(&mut self, element_id: u64, element_type: ElementType) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetElementTypeInCue {
                bank_id,
                cue_id,
                element_id,
                element_type,
            },
            false,
        );
    }

    /// Set how the element plays (its behavior settings, as `opentone_format::behavior` writes
    /// them).
    pub fn set_behavior(&mut self, element_id: u64, params: Option<Value>) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::SetElementBehaviorParams {
                bank_id,
                cue_id,
                element_id,
                params,
            },
            false,
        );
    }

    /// Give a linked element its own copy of the contents it shares.
    pub fn unlink_element(&mut self, element_id: u64) {
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::UnlinkElement {
                bank_id,
                cue_id,
                element_id,
            },
            false,
        );
    }

    /// Move `element` to start `start_seconds` into the cue and last `length_seconds`, on its
    /// own track (see [`element_span`]).
    pub fn set_element_timing(
        &mut self,
        element: &ElementInfo,
        start_seconds: f64,
        length_seconds: f64,
        rate: u32,
    ) {
        let (start, duration) = element_span(start_seconds, length_seconds, rate);
        let (bank_id, cue_id) = (self.bank_id, self.cue_id);
        self.send(
            EngineMessage::MoveElementInCue {
                bank_id,
                cue_id,
                element_id: element.id,
                new_layer_id: element.layer_id,
                new_start_time_samples: start,
                new_duration_samples: duration,
            },
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_element_span_keeps_to_the_shortest_element() {
        assert_eq!(element_span(1.5, 2.0, 48_000), (72_000, 96_000));
        assert_eq!(element_span(-1.0, 0.0, 48_000), (0, 480));
        assert_eq!(element_span(0.0, 0.0, 0), (0, 1));
    }

    #[test]
    fn new_curves_and_follows_read_the_first_parameter_across_its_range() {
        let mut state = DawState::new(48_000);
        assert_eq!(default_parameter(&state), "intensity");
        assert_eq!(parameter_range(&state, "intensity"), (0.0, 1.0));

        let mut info =
            opentone_runtime::SessionInfo::from(&opentone_runtime::Session::new("s".into()));
        info.parameters.push(opentone_runtime::ParameterInfo {
            name: "tension".into(),
            value: 2.0,
            is_set: false,
            definition: Some(opentone_runtime::ParameterDef::new(2.0, -1.0, 4.0)),
            is_read: true,
            labels: Vec::new(),
        });
        state.session = Some(info);
        assert_eq!(default_parameter(&state), "tension");
        let curve = new_volume_curve(&state);
        assert_eq!(curve.parameter, "tension");
        assert_eq!(curve.points(), &[(-1.0, f32::NEG_INFINITY), (4.0, 0.0)]);
        let follow = new_follow(&state, "cutoff", 300.0);
        assert_eq!(follow.points, vec![(-1.0, 300.0), (4.0, 300.0)]);
        assert_eq!(new_jump_condition(&state).key, "tension");
    }

    #[test]
    fn a_rule_may_be_for_its_own_cue_or_one_no_other_rule_is_for() {
        let rule = |to| CueRule {
            to,
            leave: None,
            enter: None,
            bridge: None,
        };
        let others = [(0, 1), (0, 2), (1, 0)];
        let rules = [rule((0, 1)), rule((0, 2))];
        assert_eq!(rule_targets(&others, &rules, 0), [(0, 1), (1, 0)]);
        assert_eq!(rule_targets(&others, &rules, 1), [(0, 2), (1, 0)]);
    }
}
