//! A track effect compiled for the audio thread: its settings, the parameters some of them
//! follow, and its signal state (filter memory, delay and reverb buffers), all allocated when
//! the graph is built.

use crate::dsp::{Biquad, Coeffs, DelayLine, Reverb};
use crate::graph::ParamSlot;
use crate::layer::effects::{follow_value, sorted_points};
use crate::layer::{Effect, EffectKind};

/// How far settings move towards new values each block, so a parameter sweeping a cutoff or a
/// delay time does not step audibly.
const SMOOTHING: f32 = 0.3;

enum State {
    Filter(Biquad),
    Eq([Biquad; 3]),
    Delay(DelayLine),
    Reverb(Box<Reverb>),
}

/// A followed setting: `(setting index, parameter index in CueGraph::params, points sorted by
/// parameter value)`.
type Followed = (usize, usize, Box<[(f32, f32)]>);

pub(crate) struct EffectNode {
    kind: EffectKind,
    enabled: bool,
    follow: Box<[Followed]>,
    /// The settings in force, gliding towards their targets.
    now: [f32; 4],
    state: State,
}

impl EffectNode {
    /// Compile `effect` at `rate`; `slot` gives a parameter's index in the graph's
    /// parameters (adding it if need be).
    pub(crate) fn build(effect: &Effect, rate: u32, slot: &mut dyn FnMut(&str) -> usize) -> Self {
        let names = effect.kind.setting_names();
        let follow = effect
            .follow
            .iter()
            .filter_map(|f| {
                let index = names.iter().position(|n| *n == f.setting)?;
                Some((index, slot(&f.parameter), sorted_points(&f.points).into()))
            })
            .collect();
        let state = match effect.kind {
            EffectKind::LowPass { .. } | EffectKind::HighPass { .. } => {
                State::Filter(Biquad::default())
            }
            EffectKind::Eq3 { .. } => State::Eq([Biquad::default(); 3]),
            EffectKind::Delay { .. } => State::Delay(DelayLine::new(rate)),
            EffectKind::Reverb { .. } => State::Reverb(Box::new(Reverb::new(rate))),
        };
        Self {
            kind: effect.kind.clone(),
            enabled: effect.enabled,
            follow,
            now: effect.kind.values(),
            state,
        }
    }

    /// Take over `old`'s signal state (filter memory, delay and reverb buffers) and settings
    /// in force, if it is the same kind, so an edit does not cut a tail off. `old` gets this
    /// one's state, to be freed with it.
    pub(crate) fn adopt(&mut self, old: &mut EffectNode) {
        if self.kind.same_kind(&old.kind) {
            std::mem::swap(&mut self.state, &mut old.state);
            self.now = old.now;
        }
    }

    /// Jump the settings to where `params` put them, with no glide (a new graph, or a fresh
    /// start).
    pub(crate) fn settle(&mut self, params: &[ParamSlot]) {
        self.now = self.targets(params);
    }

    /// Back to the start: settings settled, and no tail left from before.
    pub(crate) fn reset(&mut self, params: &[ParamSlot]) {
        self.settle(params);
        match &mut self.state {
            State::Filter(filter) => filter.clear(),
            State::Eq(bands) => bands.iter_mut().for_each(Biquad::clear),
            State::Delay(line) => line.clear(),
            State::Reverb(reverb) => reverb.clear(),
        }
    }

    /// The settings it heads for, with followed settings read from `params`.
    fn targets(&self, params: &[ParamSlot]) -> [f32; 4] {
        let mut values = self.kind.values();
        for (index, slot, points) in self.follow.iter() {
            if let Some(v) = params
                .get(*slot)
                .and_then(|p| follow_value(points, p.value))
            {
                values[*index] = v;
            }
        }
        self.kind.with_values(values).values()
    }

    /// Process interleaved stereo `bus` in place at `rate`.
    pub(crate) fn process(&mut self, bus: &mut [f32], params: &[ParamSlot], rate: u32) {
        if !self.enabled {
            return;
        }
        let targets = self.targets(params);
        for (now, target) in self.now.iter_mut().zip(targets) {
            *now += (target - *now) * SMOOTHING;
            if (target - *now).abs() < 1e-4 {
                *now = target;
            }
        }
        let v = self.now;
        match (&self.kind, &mut self.state) {
            (EffectKind::LowPass { .. }, State::Filter(filter)) => {
                filter.coeffs = Coeffs::low_pass(rate, v[0], v[1]);
                filter.process(bus);
            }
            (EffectKind::HighPass { .. }, State::Filter(filter)) => {
                filter.coeffs = Coeffs::high_pass(rate, v[0], v[1]);
                filter.process(bus);
            }
            (EffectKind::Eq3 { .. }, State::Eq([low, mid, high])) => {
                low.coeffs = Coeffs::shelf(rate, 200.0, v[0], false);
                mid.coeffs = Coeffs::peaking(rate, v[2], 0.9, v[1]);
                high.coeffs = Coeffs::shelf(rate, 4000.0, v[3], true);
                low.process(bus);
                mid.process(bus);
                high.process(bus);
            }
            (EffectKind::Delay { .. }, State::Delay(line)) => {
                let frames = (v[0] * rate as f32 / 1000.0) as usize;
                line.process(bus, frames, v[1], v[2]);
            }
            (EffectKind::Reverb { .. }, State::Reverb(reverb)) => {
                reverb.process(bus, v[0], v[1], v[2]);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer::Follow;

    fn delay() -> Effect {
        Effect::new(EffectKind::Delay {
            time_ms: 1.0,
            feedback: 0.9,
            mix: 1.0,
        })
    }

    #[test]
    fn a_reset_forgets_the_tail() {
        let mut node = EffectNode::build(&delay(), 48_000, &mut |_| 0);
        let mut bus = vec![0.0; 512];
        bus[0] = 1.0;
        node.process(&mut bus, &[], 48_000);
        node.reset(&[]);
        let mut after = vec![0.0; 512];
        node.process(&mut after, &[], 48_000);
        assert!(after.iter().all(|&s| s == 0.0), "the echo rang on");
    }

    #[test]
    fn followed_settings_start_where_the_parameter_is() {
        let mut effect = delay();
        effect.follow.push(Follow {
            setting: "mix".into(),
            parameter: "wet".into(),
            points: vec![(0.0, 0.0), (1.0, 1.0)],
        });
        let params = [ParamSlot::new(0, 0.25)];
        let mut node = EffectNode::build(&effect, 48_000, &mut |_| 0);
        node.settle(&params);
        assert_eq!(node.now[2], 0.25);
    }

    #[test]
    fn a_one_point_curve_holds_for_any_value() {
        let follow = Follow {
            setting: "mix".into(),
            parameter: "wet".into(),
            points: vec![(0.5, 0.75)],
        };
        assert_eq!(follow.value(f32::NAN), Some(0.75));
        assert_eq!(follow.value(2.0), Some(0.75));
    }
}
