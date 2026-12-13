//! The render graph: one cue compiled into flat arrays for the audio thread.
//!
//! The engine handle builds a [`CueGraph`] from the editable model whenever the active cue
//! changes, and hands it to the audio thread boxed. Its structure (layers, elements, clips)
//! never changes after that; the audio thread only updates the small playback state stored
//! alongside it (which clip each element plays, smoothed layer gains). When a newer graph of
//! the same cue arrives, that state is copied across by ID, so edits never interrupt playback.
//!
//! Nothing here allocates or frees memory after [`CueGraph::build`].

use std::sync::Arc;

use crate::assets::AudioData;
use crate::cue::{JumpAt, JumpTo};
use crate::effect_node::EffectNode;
use crate::element::element::CmpOp;
use crate::element::element::{CompiledConditional, CompiledPredicate, ConditionalStrategy};
use crate::element::{CrossfadeCurve, Element, ElementType};
use crate::layer::curve::gain_at;
use crate::{BankId, Cue, CueId};

/// Most clips an element can play at once (Conditional Weighted/AllPass).
pub const MAX_ACTIVE_CLIPS: usize = 4;

/// Time constant of the layer gain smoothing, in seconds. Volume, pan, mute and solo changes
/// glide over a few milliseconds instead of stepping, which would click.
const GAIN_SMOOTHING_SECONDS: f32 = 0.005;

/// What an element is doing, as reported to the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ElementActivity {
    /// Which pass through the element this is: 1 the first time, 0 before it has played.
    pub pass: u32,
    /// The clips it chooses now: bit `i` for its clip `i` (the first 64). 0 while the
    /// playhead is outside it.
    pub clips: u64,
}

/// Receives `(element id, activity)` whenever an element's activity changes.
pub(crate) type ActivityReport<'a> = &'a mut dyn FnMut(u64, ElementActivity);

pub struct CueGraph {
    pub(crate) key: (BankId, CueId),
    /// Mixer bus slot index (`0..MAX_BUSES`) this cue routes to.
    pub(crate) bus: u8,
    /// `(start, end)` when looping is on and the range is non-empty.
    pub(crate) loop_range: Option<(u64, u64)>,
    layers: Box<[LayerNode]>,
    elements: Box<[ElementNode]>,
    clips: Box<[ClipNode]>,
    element_states: Box<[ElementState]>,
    /// Current (smoothed) left/right gain of each layer.
    layer_gains: Box<[[f32; 2]]>,
    /// `(element id, index)` sorted by id, for carrying state across graphs.
    element_index: Box<[(u64, usize)]>,
    /// `(layer id, index)` sorted by id.
    layer_index: Box<[(u64, usize)]>,
    /// Each engine parameter the cue reads, with the value it reads now.
    params: Box<[ParamSlot]>,
    /// The parameter values rules read for the current pass, for elements that hear
    /// parameter changes at the next pass: one per rule (see `ElementNode::latch`).
    latched: Box<[f32]>,
    /// `(position, marker id)`, sorted by position.
    markers: Box<[(u64, u64)]>,
    /// `(position, bar, beat)` of the tempo map, sorted by position.
    beats: Box<[(u64, u32, u32)]>,
    /// Where the cue's last element ends.
    pub(crate) cue_end: u64,
    jumps: Box<[JumpNode]>,
}

/// A jump region, compiled.
struct JumpNode {
    id: u64,
    start: u64,
    end: u64,
    /// The parameter (an index in `CueGraph::params`), comparison and value; `None`: always.
    condition: Option<(usize, CmpOp, f32)>,
    /// Points it may jump at, sorted: its end, or the matching markers inside it.
    points: Box<[u64]>,
    /// Where it lands; `None` if its destination marker does not exist (it never jumps).
    to: Option<u64>,
}

/// A jump the playhead will make if nothing changes first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct JumpAhead {
    /// Where it jumps from, and to.
    pub(crate) at: u64,
    pub(crate) to: u64,
    pub(crate) id: u64,
}

/// An engine parameter as a graph reads it: the value set, and the value read now, which
/// glides towards it at the parameter's speeds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParamSlot {
    pub(crate) id: u32,
    /// The value set (kept in the parameter's range), or its default.
    pub(crate) target: f32,
    /// The value rules read now.
    pub(crate) value: f32,
    /// Units per second towards a higher target (0: at once).
    pub(crate) rise: f32,
    /// Units per second towards a lower target (0: at once).
    pub(crate) fall: f32,
}

impl ParamSlot {
    /// Parameter `id`, at `value` and followed at once.
    pub(crate) fn new(id: u32, value: f32) -> Self {
        Self {
            id,
            target: value,
            value,
            rise: 0.0,
            fall: 0.0,
        }
    }

    /// The same, followed at these speeds (see [`crate::ParameterDef::rise`]).
    pub(crate) fn with_speed(self, rise: f32, fall: f32) -> Self {
        Self { rise, fall, ..self }
    }

    /// Move the value read towards the target, as `seconds` pass.
    fn glide(&mut self, seconds: f32) {
        let distance = self.target - self.value;
        let speed = if distance > 0.0 { self.rise } else { self.fall };
        let step = speed * seconds;
        self.value = if speed <= 0.0 || distance.abs() <= step {
            self.target
        } else {
            self.value + step.copysign(distance)
        };
    }
}

/// Receives `(parameter id, value read now, still moving)` as a parameter glides.
pub(crate) type ParamReport<'a> = &'a mut dyn FnMut(u32, f32, bool);

struct LayerNode {
    /// Gains from the layer's volume and pan (zero when muted or soloed out).
    base: [f32; 2],
    /// The parameter its volume follows and the curve, if it follows one.
    curve: Option<LayerCurve>,
    elements: Span,
    /// Its effects, in order.
    effects: Box<[EffectNode]>,
    /// Whether it was silent (and its effects not run) last segment. Its effects forget
    /// their tails as it falls silent, so it comes back without a tail held meanwhile.
    silent: bool,
}

/// A layer's volume following a parameter.
struct LayerCurve {
    /// Index of the parameter in `CueGraph::params`.
    param: usize,
    /// (parameter value, gain in decibels), sorted by value.
    points: Box<[(f32, f32)]>,
}

impl LayerNode {
    /// Gains to glide towards, with the parameters at `params`.
    fn target(&self, params: &[ParamSlot]) -> [f32; 2] {
        match &self.curve {
            Some(curve) => {
                let value = params.get(curve.param).map_or(0.0, |p| p.value);
                let gain = gain_at(&curve.points, value);
                [self.base[0] * gain, self.base[1] * gain]
            }
            None => self.base,
        }
    }
}

struct ElementNode {
    id: u64,
    kind: ElementType,
    start: u64,
    end: u64,
    clips: Span,
    conditional: Option<CompiledConditional>,
    /// For each conditional rule, the index in `CueGraph::params` of the parameter it reads
    /// (`NO_PARAM` for rules that read none).
    rule_params: Box<[usize]>,
    curve: CrossfadeCurve,
    /// Length of the crossfade when a Conditional element's choice changes within a pass,
    /// in frames (0 cuts).
    switch_len: u64,
    switch_curve: CrossfadeCurve,
    /// The element's slots in `CueGraph::latched`, one per rule, if it reads parameters as
    /// each pass starts; empty otherwise.
    latch: Span,
    /// How a Random element chooses.
    random: RandomNode,
}

/// A Random element's settings, compiled.
struct RandomNode {
    shuffle: bool,
    avoid_last: u8,
    remember: bool,
    /// One per clip.
    weights: Box<[f32]>,
}

/// What a Random element has played: enough to carry on choosing as it was, in another
/// graph of its cue (an edit) or a later play (when it remembers).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RandomHistory {
    current_index: usize,
    /// The clips played most recently, newest first.
    recent: [u32; 8],
    recent_len: u8,
    /// The shuffle round under way, if any.
    round: Option<ShuffleRound>,
}

/// A round of a shuffle. Its order is a weighted random permutation of the clips, drawn
/// from `seed` (see [`shuffle_key`]): clip `i` comes before clip `j` when its key is smaller.
/// The round walks through that order, so what is left of it is every clip ordered after
/// `cursor`, plus any it set aside for having played too recently. Nothing is stored per
/// clip, so any number of clips fits in a fixed size the audio thread can copy.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShuffleRound {
    seed: u32,
    /// The key and index of the last clip taken from the order; `None` before the first.
    cursor: Option<(f64, u32)>,
    /// Clips the walk passed while they were among the last few played, in walk order.
    deferred: [u32; 8],
    deferred_len: u8,
}

/// Clip `index`'s place in the shuffle round drawn from `seed`: smaller comes first. Ordering
/// by `-ln(u) / weight`, with `u` uniform, draws clips by weight without replacement, the same
/// as choosing each next clip by weight among those left. Clips of weight 0 come last, in
/// index order.
fn shuffle_key(seed: u32, index: u32, weight: f32) -> (f64, u32) {
    if !(weight > 0.0 && weight.is_finite()) {
        return (f64::INFINITY, index);
    }
    let u = f64::from((mix(seed, index, 0x5B0F) >> 8) + 1) / f64::from(1u32 << 24);
    (-u.ln() / f64::from(weight), index)
}

impl ShuffleRound {
    fn new(seed: u32) -> Self {
        Self {
            seed,
            cursor: None,
            deferred: [0; 8],
            deferred_len: 0,
        }
    }

    fn deferred(&self) -> &[u32] {
        &self.deferred[..self.deferred_len as usize]
    }

    /// Drop set-aside clips an edit has removed.
    fn forget_past(&mut self, n: usize) {
        let mut kept = 0;
        for k in 0..self.deferred_len as usize {
            if (self.deferred[k] as usize) < n {
                self.deferred[kept] = self.deferred[k];
                kept += 1;
            }
        }
        self.deferred_len = kept as u8;
    }

    /// The first clip of the order after the cursor, with its key.
    fn next(&self, n: usize, weight: &dyn Fn(usize) -> f32) -> Option<(f64, u32)> {
        (0..n as u32)
            .map(|i| shuffle_key(self.seed, i, weight(i as usize)))
            .filter(|&key| self.cursor.is_none_or(|cursor| key > cursor))
            .min_by(|a, b| a.partial_cmp(b).expect("keys are never NaN"))
    }

    /// Whether every clip has played this round.
    fn is_over(&self, n: usize, weight: &dyn Fn(usize) -> f32) -> bool {
        self.deferred_len == 0 && self.next(n, weight).is_none()
    }

    /// Take the round's next clip that is not `avoided`, setting aside those that are; with
    /// nothing else left, the earliest set aside. The round must not be over.
    fn take(
        &mut self,
        n: usize,
        weight: &dyn Fn(usize) -> f32,
        avoided: &dyn Fn(usize) -> bool,
    ) -> usize {
        // Clips set aside came earlier in the order, so they go first once they may.
        if let Some(k) = self.deferred().iter().position(|&i| !avoided(i as usize)) {
            return self.remove_deferred(k);
        }
        while let Some(key) = self.next(n, weight) {
            self.cursor = Some(key);
            let index = key.1;
            if !avoided(index as usize) || self.deferred_len as usize == self.deferred.len() {
                return index as usize;
            }
            self.deferred[self.deferred_len as usize] = index;
            self.deferred_len += 1;
        }
        self.remove_deferred(0)
    }

    fn remove_deferred(&mut self, k: usize) -> usize {
        let index = self.deferred[k];
        self.deferred
            .copy_within(k + 1..self.deferred_len as usize, k);
        self.deferred_len -= 1;
        index as usize
    }
}

const NO_PARAM: usize = usize::MAX;

struct ClipNode {
    /// Timeline position of the clip's first frame.
    start: u64,
    /// Timeline end (exclusive), cut off at the element's end.
    end: u64,
    /// Frame of the audio played at `start`.
    src_offset: u64,
    /// `None` while the clip's bank is unloaded: the clip is silent.
    data: Option<Arc<AudioData>>,
    gain: f32,
    /// Fade-in and fade-out lengths, in frames, and where the fade-out starts on the
    /// timeline (measured from the clip's own end, wherever the element cuts it off).
    fade_in: u64,
    fade_out: u64,
    fade_out_start: u64,
    fade_curve: CrossfadeCurve,
}

#[derive(Clone, Copy)]
struct Span {
    first: usize,
    len: usize,
}

impl Span {
    fn range(self) -> std::ops::Range<usize> {
        self.first..self.first + self.len
    }
}

impl CueGraph {
    /// Compile `cue`. Runs off the audio thread (it allocates).
    ///
    /// `seed` makes this graph's random choices differ from any other's. `resolve` maps an
    /// engine parameter name to its ID and current value.
    pub(crate) fn build(
        key: (BankId, CueId),
        cue: &Cue,
        seed: u64,
        resolve: &mut dyn FnMut(&str) -> ParamSlot,
    ) -> Box<Self> {
        let any_solo = cue.layers.iter().any(|l| l.solo);
        let mut layers = Vec::with_capacity(cue.layers.len());
        let mut elements = Vec::new();
        let mut clips = Vec::new();
        let mut params = Vec::new();
        let mut latched = 0;
        for layer in &cue.layers {
            let first = elements.len();
            for element in &layer.elements {
                elements.push(ElementNode::build(
                    element,
                    cue.sample_rate,
                    &mut clips,
                    &mut params,
                    &mut latched,
                    resolve,
                ));
            }
            let curve = layer.volume_curve.as_ref().map(|curve| LayerCurve {
                param: param_slot(&mut params, resolve, &curve.parameter),
                points: curve.points().into(),
            });
            let effects = layer
                .effects
                .iter()
                .map(|effect| {
                    EffectNode::build(effect, cue.sample_rate, &mut |name| {
                        param_slot(&mut params, resolve, name)
                    })
                })
                .collect();
            layers.push(LayerNode {
                effects,
                base: if layer.is_audible(any_solo) {
                    layer.gains()
                } else {
                    [0.0; 2]
                },
                curve,
                elements: Span {
                    first,
                    len: elements.len() - first,
                },
                silent: false,
            });
        }
        let mut element_index: Vec<(u64, usize)> = elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
        element_index.sort_unstable();
        let mut layer_index: Vec<(u64, usize)> = cue
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| (l.id, i))
            .collect();
        layer_index.sort_unstable();
        let loop_range = (cue.loop_enabled && cue.loop_end > cue.loop_start)
            .then_some((cue.loop_start, cue.loop_end));
        let beats = cue.beats(cue.beat_horizon());
        let mut markers: Vec<(u64, u64)> = cue.markers.iter().map(|m| (m.position, m.id)).collect();
        markers.sort_unstable();
        let jumps = cue
            .jumps
            .iter()
            .filter(|j| j.end > j.start)
            .map(|jump| JumpNode {
                id: jump.id,
                start: jump.start,
                end: jump.end,
                condition: jump
                    .condition
                    .as_ref()
                    .map(|c| (param_slot(&mut params, resolve, &c.key), c.op, c.value)),
                points: match &jump.at {
                    JumpAt::End => Box::new([jump.end]),
                    JumpAt::NextBeat | JumpAt::NextBar => {
                        let bars = jump.at == JumpAt::NextBar;
                        beats
                            .iter()
                            .filter(|b| !bars || b.beat == 1)
                            .map(|b| b.position)
                            .filter(|&p| p > jump.start && p <= jump.end)
                            .collect()
                    }
                    JumpAt::NextMarker { named } => {
                        let mut points: Vec<u64> = cue
                            .markers
                            .iter()
                            .filter(|m| named.as_ref().is_none_or(|n| *n == m.name))
                            .map(|m| m.position)
                            .filter(|&p| p > jump.start && p <= jump.end)
                            .collect();
                        points.sort_unstable();
                        points.into()
                    }
                },
                to: match &jump.to {
                    JumpTo::Start => Some(jump.start),
                    JumpTo::Marker(name) => cue.marker_position(name),
                },
            })
            .collect();
        // Followed effect settings start where the parameters are, not at their base.
        for effect in layers.iter_mut().flat_map(|l| l.effects.iter_mut()) {
            effect.settle(&params);
        }
        Box::new(Self {
            key,
            bus: 0,
            loop_range,
            element_states: elements
                .iter()
                .map(|e| ElementState::new(mix(seed as u32, (seed >> 32) as u32, e.id as u32)))
                .collect(),
            layer_gains: layers.iter().map(|l| l.target(&params)).collect(),
            layers: layers.into(),
            elements: elements.into(),
            clips: clips.into(),
            element_index: element_index.into(),
            layer_index: layer_index.into(),
            params: params.into(),
            latched: vec![0.0; latched].into(),
            markers: markers.into(),
            beats: beats.iter().map(|b| (b.position, b.bar, b.beat)).collect(),
            cue_end: cue.duration_samples(),
            jumps,
        })
    }

    /// Set the value of engine parameter `id`, if this cue reads it. The value read glides
    /// there at the parameter's speeds, or jumps there if `immediate` (reported if it was
    /// on its way somewhere).
    pub(crate) fn set_param(&mut self, id: u32, value: f32, immediate: bool, report: ParamReport) {
        if let Some(slot) = self.params.iter_mut().find(|p| p.id == id) {
            slot.target = value;
            if immediate && slot.value != value {
                slot.value = value;
                report(id, value, false);
            }
        }
    }

    /// The histories of the Random elements that remember across plays, by element ID.
    pub(crate) fn remembered(&self) -> impl Iterator<Item = (u64, RandomHistory)> + '_ {
        self.elements
            .iter()
            .zip(self.element_states.iter())
            .filter(|(node, state)| {
                node.kind == ElementType::Random
                    && node.random.remember
                    && (state.has_played || state.restored)
            })
            .map(|(node, state)| (node.id, state.history))
    }

    /// Carry on a remembering Random element's history from an earlier play: its first
    /// pass chooses against it (avoiding the last clips, going on with a shuffle) rather than
    /// afresh. It has still not played in this play, so its passes count from the first.
    pub(crate) fn restore(&mut self, element: u64, history: RandomHistory) {
        if let Ok(i) = self.element_index.binary_search_by_key(&element, |e| e.0) {
            let i = self.element_index[i].1;
            let node = &self.elements[i];
            if node.kind == ElementType::Random && node.random.remember {
                let state = &mut self.element_states[i];
                // Only the history: what it plays comes from its first pass's choice (and an
                // edit changing its type before then carries its state, so its first clip).
                state.history = history;
                state.restored = true;
            }
        }
    }

    /// The first jump the playhead would make after `playhead`: among the regions not yet
    /// passed whose condition holds now, the earliest point strictly after `playhead`.
    pub(crate) fn next_jump(&self, playhead: u64) -> Option<JumpAhead> {
        self.jumps
            .iter()
            .filter(|j| playhead < j.end)
            .filter(|j| self.condition_holds(j))
            .filter_map(|j| {
                let at = *j.points.iter().find(|&&p| p > playhead)?;
                Some(JumpAhead {
                    at,
                    to: j.to?,
                    id: j.id,
                })
            })
            .min_by_key(|j| j.at)
    }

    /// The jump to make with the playhead exactly at `playhead`, if a region whose condition
    /// holds may jump there.
    pub(crate) fn jump_at(&self, playhead: u64) -> Option<JumpAhead> {
        self.jumps
            .iter()
            .filter(|j| j.start < playhead && playhead <= j.end)
            .filter(|j| self.condition_holds(j))
            .filter(|j| j.points.contains(&playhead))
            .find_map(|j| {
                Some(JumpAhead {
                    at: playhead,
                    to: j.to?,
                    id: j.id,
                })
            })
    }

    fn condition_holds(&self, jump: &JumpNode) -> bool {
        jump.condition.is_none_or(|(slot, op, value)| {
            op.compare(self.params.get(slot).map_or(0.0, |p| p.value), value)
        })
    }

    /// The beats from `from` (inclusive) to `to` (exclusive), as `(position, bar, beat)`.
    pub(crate) fn beats_in(&self, from: u64, to: u64) -> &[(u64, u32, u32)] {
        let first = self.beats.partition_point(|b| b.0 < from);
        let last = self.beats.partition_point(|b| b.0 < to);
        &self.beats[first..last.max(first)]
    }

    /// The markers from `from` (inclusive) to `to` (exclusive), as `(position, id)`.
    pub(crate) fn markers_in(&self, from: u64, to: u64) -> &[(u64, u64)] {
        let first = self.markers.partition_point(|m| m.0 < from);
        let last = self.markers.partition_point(|m| m.0 < to);
        &self.markers[first..last.max(first)]
    }

    /// Take the parameters' values (set and read now) from `other`, for those both read.
    pub(crate) fn adopt_params(&mut self, other: &CueGraph) {
        for slot in self.params.iter_mut() {
            if let Some(was) = other.params.iter().find(|p| p.id == slot.id) {
                slot.target = was.target;
                slot.value = was.value;
            }
        }
    }

    /// Let `frames` frames pass for the parameters: each moves towards its target at its
    /// speed. Reports every value that moved.
    pub(crate) fn glide(&mut self, frames: usize, sample_rate: u32, report: ParamReport) {
        let seconds = frames as f32 / sample_rate.max(1) as f32;
        for slot in self.params.iter_mut().filter(|p| p.value != p.target) {
            slot.glide(seconds);
            report(slot.id, slot.value, slot.value != slot.target);
        }
    }

    /// Bring every gliding parameter to its target at once, reporting each.
    pub(crate) fn settle_params(&mut self, report: ParamReport) {
        for slot in self.params.iter_mut().filter(|p| p.value != p.target) {
            slot.value = slot.target;
            report(slot.id, slot.value, false);
        }
    }

    /// Continue playback where `old` (an earlier graph of the same cue) left off: copy the
    /// playback state of every element and layer that still exists, and the value each
    /// parameter has reached.
    pub(crate) fn adopt_state(&mut self, old: &mut CueGraph) {
        for slot in self.params.iter_mut() {
            if let Some(was) = old.params.iter().find(|p| p.id == slot.id) {
                slot.value = was.value;
            }
        }
        for &(id, i) in self.element_index.iter() {
            if let Ok(j) = old.element_index.binary_search_by_key(&id, |e| e.0) {
                let j = old.element_index[j].1;
                self.element_states[i] = old.element_states[j];
                // The values read for this pass carry over while the rules do; rules
                // changed midway read the parameters as they are now.
                let (new, was) = (self.elements[i].latch, old.elements[j].latch);
                if new.len == was.len {
                    self.latched[new.range()].copy_from_slice(&old.latched[was.range()]);
                } else {
                    self.elements[i].latch_params(&self.params, &mut self.latched);
                }
            }
        }
        for &(id, i) in self.layer_index.iter() {
            if let Ok(j) = old.layer_index.binary_search_by_key(&id, |l| l.0) {
                let j = old.layer_index[j].1;
                self.layer_gains[i] = old.layer_gains[j];
                self.layers[i].silent = old.layers[j].silent;
                // Effects keep ringing through an edit.
                for (new, was) in self.layers[i]
                    .effects
                    .iter_mut()
                    .zip(old.layers[j].effects.iter_mut())
                {
                    new.adopt(was);
                }
            }
        }
    }

    /// Back to the start: every element forgets its passes, gains and parameters jump to
    /// their targets, and effects forget their tails.
    pub(crate) fn reset(&mut self) {
        self.settle_params(&mut |_, _, _| {});
        self.element_states.iter_mut().for_each(ElementState::reset);
        self.settle_gains();
        for effect in self.layers.iter_mut().flat_map(|l| l.effects.iter_mut()) {
            effect.reset(&self.params);
        }
    }

    /// Jump layer gains to their targets. Gains only need to glide while audio is playing.
    pub(crate) fn settle_gains(&mut self) {
        for (gain, layer) in self.layer_gains.iter_mut().zip(self.layers.iter()) {
            *gain = layer.target(&self.params);
        }
    }

    /// Report every element as idle, and forget what was reported: the graph's playback
    /// state is about to be thrown away (stop, another cue, no cue).
    pub(crate) fn forget_activity(&mut self, report: ActivityReport) {
        for (state, node) in self.element_states.iter_mut().zip(self.elements.iter()) {
            if state.shown != ElementActivity::default() {
                state.shown = ElementActivity::default();
                report(node.id, state.shown);
            }
        }
    }

    /// Start a new pass of every element now, as if the loop had wrapped at `playhead`:
    /// elements under the playhead choose again at once (and report it), the others when
    /// next entered.
    pub(crate) fn next_pass(&mut self, playhead: u64, report: ActivityReport) {
        let Self {
            elements,
            element_states,
            params,
            latched,
            ..
        } = self;
        for (state, node) in element_states.iter_mut().zip(elements.iter()) {
            state.pass_active = false;
            if node.contains(playhead) {
                let selection = state.select(node, playhead, params, latched);
                state.show(node, &selection, playhead, report);
            }
        }
    }

    /// The playhead jumped to `position` (seek). Reports what each element now chooses, so
    /// the editor shows it even while stopped.
    pub(crate) fn seek(&mut self, position: u64, report: ActivityReport) {
        let Self {
            elements,
            element_states,
            params,
            latched,
            ..
        } = self;
        for (state, node) in element_states.iter_mut().zip(elements.iter()) {
            state.land(node, position);
            // A jump: what was read for the pass no longer holds.
            node.latch_params(params, latched);
            let selection = state.select(node, position, params, latched);
            state.show(node, &selection, position, report);
        }
    }

    /// The loop wrapped, or a jump region jumped: every element starts a new pass when next
    /// entered (its first, if it has not played yet).
    pub(crate) fn wrap(&mut self) {
        for state in self.element_states.iter_mut() {
            state.pass_active = false;
            state.jumped = false;
        }
    }

    /// Mix `out.len() / 2` frames starting at timeline position `start` into `out`
    /// (interleaved stereo). `bus` is scratch space at least as long as `out`. `sample_rate`
    /// sets the gain smoothing speed.
    /// Elements whose activity changes are reported through `report`.
    pub(crate) fn render(
        &mut self,
        start: u64,
        out: &mut [f32],
        bus: &mut [f32],
        sample_rate: u32,
        report: ActivityReport,
    ) {
        let frames = out.len() / 2;
        let end = start + frames as u64;
        let bus = &mut bus[..out.len()];
        let smoothing = gain_smoothing(sample_rate);
        let Self {
            layers,
            elements,
            clips,
            element_states,
            layer_gains,
            params,
            latched,
            ..
        } = self;
        for (layer, gain) in layers.iter_mut().zip(layer_gains.iter_mut()) {
            // A layer that is silent and staying silent still advances its elements' passes,
            // so behaviors keep their place, but renders nothing.
            let target = layer.target(params);
            let silent = *gain == [0.0; 2] && target == [0.0; 2];
            if silent && !layer.silent {
                // Its tails have just been cut by its gain reaching zero; held frozen while
                // it is silent, they would sound when it comes back.
                for effect in layer.effects.iter_mut() {
                    effect.reset(params);
                }
            }
            layer.silent = silent;
            if !silent {
                bus.fill(0.0);
            }
            for i in layer.elements.range() {
                let node = &elements[i];
                // Evaluate at the element start if it begins inside this segment, so the
                // element's first partial segment is not skipped.
                let eval_at = if node.start >= end {
                    start
                } else {
                    start.max(node.start)
                };
                let selection = element_states[i].select(node, eval_at, params, latched);
                element_states[i].show(node, &selection, eval_at, report);
                if silent {
                    continue;
                }
                let element_clips = &clips[node.clips.range()];
                match selection {
                    Selection::Silent => {}
                    Selection::Clips(mix) => {
                        for &(index, weight) in &mix.entries[..mix.len] {
                            if let Some(clip) = element_clips.get(index) {
                                clip.render(start, bus, |_| weight);
                            }
                        }
                    }
                    Selection::Crossfade => {
                        let n = element_clips.len();
                        for (k, clip) in element_clips.iter().enumerate() {
                            clip.render(start, bus, |pos| node.crossfade_weight(k, n, pos));
                        }
                    }
                    Selection::Switch(switch) => {
                        for k in switch.clips() {
                            if let Some(clip) = element_clips.get(k) {
                                clip.render(start, bus, |pos| switch.weight(k, pos));
                            }
                        }
                    }
                }
            }
            if !silent {
                for effect in layer.effects.iter_mut() {
                    effect.process(bus, params, sample_rate);
                }
                mix_layer(out, bus, gain, target, smoothing);
            }
        }
    }

    /// Mix `out.len() / 2` output frames starting at fractional timeline position `start_pos`,
    /// advancing `pitch_ratio` timeline frames per output frame (`pitch_ratio != 1.0`), using
    /// cubic Hermite interpolation.
    pub(crate) fn render_pitched(
        &mut self,
        start_pos: f64,
        pitch_ratio: f64,
        out: &mut [f32],
        bus: &mut [f32],
        sample_rate: u32,
        report: ActivityReport,
    ) {
        let frames = out.len() / 2;
        let start = start_pos.floor() as u64;
        let end = (start_pos + frames as f64 * pitch_ratio).ceil() as u64;
        let bus = &mut bus[..out.len()];
        let smoothing = gain_smoothing(sample_rate);
        let Self {
            layers,
            elements,
            clips,
            element_states,
            layer_gains,
            params,
            latched,
            ..
        } = self;
        for (layer, gain) in layers.iter_mut().zip(layer_gains.iter_mut()) {
            let target = layer.target(params);
            let silent = *gain == [0.0; 2] && target == [0.0; 2];
            if silent && !layer.silent {
                for effect in layer.effects.iter_mut() {
                    effect.reset(params);
                }
            }
            layer.silent = silent;
            if !silent {
                bus.fill(0.0);
            }
            for i in layer.elements.range() {
                let node = &elements[i];
                let eval_at = if node.start >= end {
                    start
                } else {
                    start.max(node.start)
                };
                let selection = element_states[i].select(node, eval_at, params, latched);
                element_states[i].show(node, &selection, eval_at, report);
                if silent {
                    continue;
                }
                let element_clips = &clips[node.clips.range()];
                match selection {
                    Selection::Silent => {}
                    Selection::Clips(mix) => {
                        for &(index, weight) in &mix.entries[..mix.len] {
                            if let Some(clip) = element_clips.get(index) {
                                clip.render_pitched(start_pos, pitch_ratio, bus, |_| weight);
                            }
                        }
                    }
                    Selection::Crossfade => {
                        let n = element_clips.len();
                        for (k, clip) in element_clips.iter().enumerate() {
                            clip.render_pitched(start_pos, pitch_ratio, bus, |pos| {
                                node.crossfade_weight(k, n, pos)
                            });
                        }
                    }
                    Selection::Switch(switch) => {
                        for k in switch.clips() {
                            if let Some(clip) = element_clips.get(k) {
                                clip.render_pitched(start_pos, pitch_ratio, bus, |pos| {
                                    switch.weight(k, pos)
                                });
                            }
                        }
                    }
                }
            }
            if !silent {
                for effect in layer.effects.iter_mut() {
                    effect.process(bus, params, sample_rate);
                }
                mix_layer(out, bus, gain, target, smoothing);
            }
        }
    }
}

/// Index in `params` of the parameter `name`, adding it (as `resolve` gives it) if it is not
/// there yet.
fn param_slot(
    params: &mut Vec<ParamSlot>,
    resolve: &mut dyn FnMut(&str) -> ParamSlot,
    name: &str,
) -> usize {
    let slot = resolve(name);
    params
        .iter()
        .position(|p| p.id == slot.id)
        .unwrap_or_else(|| {
            params.push(slot);
            params.len() - 1
        })
}

/// How far a smoothed gain moves towards its target each frame at `sample_rate`.
pub(crate) fn gain_smoothing(sample_rate: u32) -> f32 {
    1.0 - (-1.0 / (GAIN_SMOOTHING_SECONDS * sample_rate.max(1) as f32)).exp()
}

/// Add `bus` into `out` at the layer gain, gliding `gain` towards `target`.
fn mix_layer(out: &mut [f32], bus: &[f32], gain: &mut [f32; 2], target: [f32; 2], smoothing: f32) {
    if *gain == target {
        for (o, b) in out
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(bus.as_chunks::<2>().0)
        {
            o[0] += b[0] * gain[0];
            o[1] += b[1] * gain[1];
        }
        return;
    }
    let [mut l, mut r] = *gain;
    for (o, b) in out
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(bus.as_chunks::<2>().0)
    {
        l += (target[0] - l) * smoothing;
        r += (target[1] - r) * smoothing;
        o[0] += b[0] * l;
        o[1] += b[1] * r;
    }
    // Land exactly on the target once inaudibly close (also keeps denormals away).
    let settle = |g: f32, t: f32| if (g - t).abs() < 1e-5 { t } else { g };
    *gain = [settle(l, target[0]), settle(r, target[1])];
}

impl ElementNode {
    /// Compile `element` (positions at `sample_rate`), adding its clips to `clips`, the
    /// parameters it reads to `params`, and the latched values it needs to `latched`.
    fn build(
        element: &Element,
        sample_rate: u32,
        clips: &mut Vec<ClipNode>,
        params: &mut Vec<ParamSlot>,
        latched: &mut usize,
        resolve: &mut dyn FnMut(&str) -> ParamSlot,
    ) -> Self {
        let first = clips.len();
        let end = element.end_samples();
        for clip in &element.clips {
            let start = element
                .start_time_samples
                .saturating_add(clip.element_offset_samples);
            // Never past the end of the audio, whatever the trim says.
            let src_offset = clip.source_offset_samples();
            let available = clip
                .data
                .as_ref()
                .map_or(u64::MAX, |d| (d.frames() as u64).saturating_sub(src_offset));
            let length = clip.len_samples().min(available);
            let clip_end = start.saturating_add(length);
            clips.push(ClipNode {
                start,
                end: clip_end.min(end),
                src_offset,
                data: clip.data.clone(),
                gain: clip.gain,
                fade_in: clip.fade_in_samples(),
                fade_out: clip.fade_out_samples(),
                fade_out_start: clip_end.saturating_sub(clip.fade_out_samples()),
                fade_curve: clip.fade_curve,
            });
        }
        let rule_params = element
            .conditional()
            .iter()
            .flat_map(|c| c.rules.iter())
            .map(|rule| match &rule.predicate {
                CompiledPredicate::ExternalParamCmp { key, .. } => param_slot(params, resolve, key),
                _ => NO_PARAM,
            })
            .collect::<Box<[usize]>>();
        let switch = element.conditional().map(|c| c.switch).unwrap_or_default();
        let latch = Span {
            first: *latched,
            len: if switch.at_next_pass {
                rule_params.len()
            } else {
                0
            },
        };
        *latched += latch.len;
        Self {
            id: element.id,
            kind: element.element_type,
            start: element.start_time_samples,
            end,
            clips: Span {
                first,
                len: clips.len() - first,
            },
            conditional: element.conditional().cloned(),
            rule_params,
            curve: element.crossfade_curve(),
            switch_len: switch.fade_ms as u64 * sample_rate as u64 / 1000,
            switch_curve: switch.curve,
            latch,
            random: {
                let settings = element.random();
                RandomNode {
                    shuffle: settings.shuffle,
                    avoid_last: settings.avoid_last,
                    remember: settings.remember,
                    weights: (0..element.clips.len())
                        .map(|i| settings.weight(i))
                        .collect(),
                }
            },
        }
    }

    /// Record the values the element's rules read for this pass, if it reads parameters as
    /// each pass starts.
    fn latch_params(&self, params: &[ParamSlot], latched: &mut [f32]) {
        let slots = &mut latched[self.latch.range()];
        for (slot, &param) in slots.iter_mut().zip(self.rule_params.iter()) {
            *slot = params.get(param).map_or(0.0, |p| p.value);
        }
    }

    fn contains(&self, position: u64) -> bool {
        position >= self.start && position < self.end
    }

    /// Weight of clip `k` of `n` at timeline position `pos` in a Crossfade element. Across the
    /// element the blend moves from clip 0 through each clip in turn and back towards clip 0,
    /// so at any moment two neighbouring clips share the output.
    fn crossfade_weight(&self, k: usize, n: usize, pos: u64) -> f32 {
        let phase = pos.saturating_sub(self.start) as f64 / (self.end - self.start) as f64;
        let segment = phase.clamp(0.0, 1.0) * n as f64;
        // Distance from clip k, going forward, in [0, n).
        let d = (segment - k as f64).rem_euclid(n as f64);
        let linear = if d < 1.0 {
            1.0 - d
        } else if d > (n - 1) as f64 {
            d - (n - 1) as f64
        } else {
            0.0
        } as f32;
        self.curve.gain(linear)
    }
}

impl ClipNode {
    /// Gain of the clip's own fades at timeline position `pos` (1 outside them).
    fn fade_gain(&self, pos: u64) -> f32 {
        let mut gain = 1.0;
        if pos < self.start + self.fade_in {
            let t = (pos - self.start) as f32 / self.fade_in as f32;
            gain *= self.fade_curve.gain(t);
        }
        if pos >= self.fade_out_start && self.fade_out > 0 {
            let left = (self.fade_out_start + self.fade_out).saturating_sub(pos);
            gain *= self.fade_curve.gain(left as f32 / self.fade_out as f32);
        }
        gain
    }

    /// Add the part of this clip inside `[start, start + bus frames)` to `bus`, scaled by the
    /// clip gain and `weight(timeline position)`.
    fn render(&self, start: u64, bus: &mut [f32], weight: impl Fn(u64) -> f32) {
        let end = start + (bus.len() / 2) as u64;
        let from = self.start.max(start);
        let to = self.end.min(end);
        if from >= to {
            return;
        }
        let src = (from - self.start + self.src_offset) as usize;
        let n = (to - from) as usize;
        let dst = (from - start) as usize;
        let Some(data) = &self.data else {
            return;
        };
        let left = &data.output_channel(0)[src..src + n];
        let right = &data.output_channel(1)[src..src + n];
        let out = &mut bus[dst * 2..(dst + n) * 2];
        // Only stretches inside a fade pay for working out its gain.
        let fading = from < self.start + self.fade_in || to > self.fade_out_start;
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let pos = from + i as u64;
            let mut g = self.gain * weight(pos);
            if fading {
                g *= self.fade_gain(pos);
            }
            frame[0] += left[i] * g;
            frame[1] += right[i] * g;
        }
    }

    /// Fractional-rate clip renderer using 4-point cubic Hermite interpolation, called only
    /// when a voice's `pitch_ratio != 1.0`.
    fn render_pitched(
        &self,
        start_pos: f64,
        pitch_ratio: f64,
        bus: &mut [f32],
        weight: impl Fn(u64) -> f32,
    ) {
        let frames = bus.len() / 2;
        if frames == 0 || self.start >= self.end {
            return;
        }
        let end_pos = start_pos + frames as f64 * pitch_ratio;
        if end_pos <= self.start as f64 || start_pos >= self.end as f64 {
            return;
        }
        let Some(data) = &self.data else {
            return;
        };
        let left = data.output_channel(0);
        let right = data.output_channel(1);
        let len = left.len();
        if len == 0 {
            return;
        }
        let clip_start_f = self.start as f64;
        let clip_end_f = self.end as f64;
        let src_offset_f = self.src_offset as f64;
        let fade_in_end = self.start + self.fade_in;
        let out = bus.as_chunks_mut::<2>().0;
        for (i, frame) in out.iter_mut().enumerate() {
            let t = start_pos + i as f64 * pitch_ratio;
            if t < clip_start_f || t >= clip_end_f {
                continue;
            }
            let src_f = (t - clip_start_f) + src_offset_f;
            let idx = src_f.floor() as usize;
            if idx >= len {
                continue;
            }
            let frac = (src_f - idx as f64) as f32;
            let i0 = idx.saturating_sub(1);
            let i1 = idx;
            let i2 = (idx + 1).min(len - 1);
            let i3 = (idx + 2).min(len - 1);
            let l = hermite(left[i0], left[i1], left[i2], left[i3], frac);
            let r = hermite(right[i0], right[i1], right[i2], right[i3], frac);
            let pos = t as u64;
            let mut g = self.gain * weight(pos);
            if pos < fade_in_end || pos >= self.fade_out_start {
                g *= self.fade_gain(pos);
            }
            frame[0] += l * g;
            frame[1] += r * g;
        }
    }
}

/// 4-point cubic Hermite (Catmull-Rom) sample interpolation.
#[inline]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

/// Which clips an element plays for the current segment.
enum Selection {
    Silent,
    /// Clip indices within the element, with weights.
    Clips(ActiveMix),
    /// Every clip, weighted by position (Crossfade).
    Crossfade,
    /// Moving from one choice to another (Conditional).
    Switch(SwitchFade),
}

/// A Conditional element crossfading from what it chose to what it chooses now.
#[derive(Clone, Copy, Debug)]
struct SwitchFade {
    from: ActiveMix,
    to: ActiveMix,
    /// Timeline position where the fade starts, and its length in frames.
    start: u64,
    len: u64,
    curve: CrossfadeCurve,
}

impl SwitchFade {
    /// Every clip either choice plays, once each.
    fn clips(&self) -> impl Iterator<Item = usize> + '_ {
        let to = self.to.entries[..self.to.len].iter().map(|e| e.0);
        let from = self.from.entries[..self.from.len]
            .iter()
            .map(|e| e.0)
            .filter(|&k| self.to.weight_of(k).is_none());
        to.chain(from)
    }

    /// Weight of clip `k` at timeline position `pos`. A clip in both choices moves straight
    /// from one weight to the other (it is the same sound, so the curve does not apply);
    /// the others fade in or out along the curve.
    fn weight(&self, k: usize, pos: u64) -> f32 {
        let t = (pos.saturating_sub(self.start) as f32 / self.len.max(1) as f32).min(1.0);
        match (self.from.weight_of(k), self.to.weight_of(k)) {
            (Some(a), Some(b)) => a + (b - a) * t,
            (None, Some(b)) => b * self.curve.gain(t),
            (Some(a), None) => a * self.curve.gain(1.0 - t),
            (None, None) => 0.0,
        }
    }

    fn done(&self, pos: u64) -> bool {
        pos < self.start || pos >= self.start.saturating_add(self.len)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ActiveMix {
    entries: [(usize, f32); MAX_ACTIVE_CLIPS],
    len: usize,
}

impl ActiveMix {
    fn empty() -> Self {
        Self {
            entries: [(0, 0.0); MAX_ACTIVE_CLIPS],
            len: 0,
        }
    }

    fn single(index: usize) -> Self {
        let mut mix = Self::empty();
        mix.push(index, 1.0);
        mix
    }

    fn push(&mut self, index: usize, weight: f32) -> bool {
        if self.len == MAX_ACTIVE_CLIPS {
            return false;
        }
        self.entries[self.len] = (index, weight);
        self.len += 1;
        true
    }

    /// Add `weight` to clip `index`, adding the clip if it is not there yet; false if it is
    /// not and there is no room. Keeps each clip once, so a fade between two mixes finds
    /// its whole weight in each.
    fn add(&mut self, index: usize, weight: f32) -> bool {
        match self.entries[..self.len].iter_mut().find(|e| e.0 == index) {
            Some(entry) => {
                entry.1 += weight;
                true
            }
            None => self.push(index, weight),
        }
    }

    /// The weight clip `k` plays at, if it plays.
    fn weight_of(&self, k: usize) -> Option<f32> {
        self.entries[..self.len]
            .iter()
            .find(|e| e.0 == k)
            .map(|e| e.1)
    }
}

/// An element's playback state: where it is in its behavior.
///
/// A *pass* is one stretch of the playhead through the element. Each new pass (re-entering
/// the element after leaving it or after the loop wrapped) advances Sequential, Round Robin
/// and Random elements to their next clip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ElementState {
    current_index: usize,
    /// Passes since the last reset, not counting the first.
    loop_count: u32,
    /// True while the playhead is inside the element during the current pass.
    pass_active: bool,
    /// True once the element has played since the last reset.
    has_played: bool,
    /// The playhead jumped (seek) into the current pass: it goes on with the same clip, but a
    /// Conditional element chooses afresh with nothing to fade from.
    jumped: bool,
    /// The activity last reported for the element.
    shown: ElementActivity,
    /// Seed of the element's random choices (Random elements, RandomChance rules). Each
    /// choice is a hash of this, the pass number and what is being chosen, so it holds for a
    /// whole pass. Changes on every reset, so no two plays make the same choices.
    rng: u32,
    /// What a Conditional element plays in this pass, and the fade to it if one is under
    /// way.
    chosen: ActiveMix,
    fade: Option<SwitchFade>,
    /// What a Random element has played.
    history: RandomHistory,
    /// `history` came from an earlier play (see [`CueGraph::restore`]), so it is worth
    /// remembering even if the element does not play this time.
    restored: bool,
}

/// Where the playhead is relative to an element's pass.
#[derive(PartialEq)]
enum Pass {
    Outside,
    /// It has just entered: a new pass starts.
    Started,
    /// It jumped to somewhere else in the pass under way.
    Resumed,
    Continues,
}

/// Hash three values into a well-mixed 32-bit number.
fn mix(a: u32, b: u32, c: u32) -> u32 {
    let mut x = a ^ b.wrapping_mul(0x9E37_79B9) ^ c.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

impl ElementState {
    fn new(seed: u32) -> Self {
        Self {
            current_index: 0,
            loop_count: 0,
            pass_active: false,
            has_played: false,
            jumped: false,
            shown: ElementActivity { pass: 0, clips: 0 },
            rng: seed,
            chosen: ActiveMix::empty(),
            fade: None,
            history: RandomHistory::default(),
            restored: false,
        }
    }

    /// Choose a Random element's next clip: by weight among those allowed (not played this
    /// round of a shuffle, not among the last few), or failing any, the least recent.
    fn choose_random(&mut self, node: &ElementNode) {
        let n = node.clips.len;
        if n <= 1 {
            self.history.current_index = 0;
            self.current_index = 0;
            return;
        }
        let random = &node.random;
        let weight = |i: usize| random.weights.get(i).copied().unwrap_or(1.0);
        let history = &mut self.history;
        let avoid = (random.avoid_last as usize).min(n - 1);
        let recent = history.recent;
        let avoided = &recent[..(history.recent_len as usize).min(avoid)];
        let is_avoided = |i: usize| avoided.contains(&(i as u32));
        let pick = if random.shuffle {
            let seed = mix(self.rng, self.loop_count, 0x5EA1);
            let round = history.round.get_or_insert(ShuffleRound::new(seed));
            round.forget_past(n);
            if round.is_over(n, &weight) {
                *round = ShuffleRound::new(seed);
            }
            round.take(n, &weight, &is_avoided)
        } else {
            // Avoiding every clip (an edit removed the rest) avoids none.
            let avoids_all = (0..n).all(is_avoided);
            let allowed = |i: usize| avoids_all || !is_avoided(i);
            let draw = (mix(self.rng, self.loop_count, 0x7A11) >> 8) as f32 / (1u32 << 24) as f32;
            let total: f32 = (0..n).filter(|&i| allowed(i)).map(weight).sum();
            let mut pick = (0..n).find(|&i| allowed(i)).unwrap_or(0);
            if total > 0.0 {
                let mut left = draw * total;
                for i in (0..n).filter(|&i| allowed(i)) {
                    let w = weight(i);
                    if w > 0.0 {
                        pick = i;
                        if left < w {
                            break;
                        }
                        left -= w;
                    }
                }
            }
            pick
        };
        history.current_index = pick;
        history.recent.copy_within(0..7, 1);
        history.recent[0] = pick as u32;
        history.recent_len = (history.recent_len + 1).min(8);
        self.current_index = pick;
    }

    fn reset(&mut self) {
        *self = Self::new(mix(self.rng, 0x5EED, 0));
    }

    /// Update pass state for a seek. Landing inside an element that has played resumes its
    /// current pass, so the clip choice does not change; landing inside one that has not
    /// played starts its first pass; landing outside means the next entry starts a new pass.
    fn land(&mut self, node: &ElementNode, position: u64) {
        let resumes = node.contains(position) && self.has_played;
        self.pass_active = resumes;
        self.jumped = resumes;
    }

    /// Track entering/leaving the element.
    fn update_pass(&mut self, node: &ElementNode, playhead: u64) -> Pass {
        if !node.contains(playhead) {
            self.pass_active = false;
            self.jumped = false;
            return Pass::Outside;
        }
        if self.pass_active {
            if std::mem::take(&mut self.jumped) {
                return Pass::Resumed;
            }
            return Pass::Continues;
        }
        self.pass_active = true;
        self.jumped = false;
        if self.has_played {
            self.loop_count = self.loop_count.wrapping_add(1);
            self.advance(node);
        } else if node.kind == ElementType::Random && node.clips.len > 0 {
            // The first pass chooses at random too, so every play starts differently.
            self.choose_random(node);
        }
        self.has_played = true;
        Pass::Started
    }

    /// Move to the next clip at the start of a new pass.
    fn advance(&mut self, node: &ElementNode) {
        let n = node.clips.len;
        if n == 0 {
            return;
        }
        match node.kind {
            ElementType::Sequential => {
                // Advance until the last clip, then hold it.
                if self.current_index + 1 < n {
                    self.current_index += 1;
                }
            }
            ElementType::RoundRobin => {
                self.current_index = (self.current_index + 1) % n;
            }
            ElementType::Random => self.choose_random(node),
            ElementType::Conditional | ElementType::Crossfade => {}
        }
    }

    /// Report the element's activity if it changed, given what it chose at `position`.
    fn show(
        &mut self,
        node: &ElementNode,
        selection: &Selection,
        position: u64,
        report: ActivityReport,
    ) {
        let bit = |index: usize| if index < 64 { 1u64 << index } else { 0 };
        let clips = match selection {
            Selection::Silent => 0,
            Selection::Clips(mix) => mix.entries[..mix.len]
                .iter()
                .filter(|(_, weight)| *weight > 0.0)
                .fold(0, |bits, &(index, _)| bits | bit(index)),
            Selection::Crossfade => {
                let n = node.clips.len;
                (0..n)
                    .filter(|&k| node.crossfade_weight(k, n, position) > 1e-3)
                    .fold(0, |bits, k| bits | bit(k))
            }
            // What it is moving to.
            Selection::Switch(fade) => fade.to.entries[..fade.to.len]
                .iter()
                .filter(|(_, weight)| *weight > 0.0)
                .fold(0, |bits, &(index, _)| bits | bit(index)),
        };
        let now = ElementActivity {
            pass: if self.has_played {
                self.loop_count.wrapping_add(1)
            } else {
                0
            },
            clips,
        };
        if now != self.shown {
            self.shown = now;
            report(node.id, now);
        }
    }

    /// What the element plays at `playhead`. `latched` is the graph's whole latched-value
    /// store; the element reads and writes its own slots.
    fn select(
        &mut self,
        node: &ElementNode,
        playhead: u64,
        params: &[ParamSlot],
        latched: &mut [f32],
    ) -> Selection {
        let n = node.clips.len;
        let pass = if n == 0 {
            Pass::Outside
        } else {
            self.update_pass(node, playhead)
        };
        if pass == Pass::Outside {
            self.fade = None;
            return Selection::Silent;
        }
        match node.kind {
            ElementType::Crossfade if n >= 2 => Selection::Crossfade,
            ElementType::Conditional => {
                // Entered or jumped into: nothing to fade from.
                let fresh = pass != Pass::Continues;
                if fresh {
                    node.latch_params(params, latched);
                }
                let now = self
                    .evaluate_conditional(node, playhead, params, &latched[node.latch.range()])
                    .unwrap_or_else(|| ActiveMix::single(0));
                self.switch_to(node, now, playhead, fresh)
            }
            _ => Selection::Clips(ActiveMix::single(self.current_index.min(n - 1))),
        }
    }

    /// Play `now`, which the rules choose at `playhead`: at once at the start of a pass (the
    /// playhead has just jumped or entered, so there is nothing to fade from) or with no fade
    /// length, else crossfading from the earlier choice. A change during a fade waits for it
    /// to finish.
    fn switch_to(
        &mut self,
        node: &ElementNode,
        now: ActiveMix,
        playhead: u64,
        new_pass: bool,
    ) -> Selection {
        if new_pass || node.switch_len == 0 {
            self.fade = None;
            self.chosen = now;
            return Selection::Clips(now);
        }
        if let Some(fade) = self.fade {
            if !fade.done(playhead) {
                return Selection::Switch(fade);
            }
            self.fade = None;
        }
        if now == self.chosen {
            return Selection::Clips(now);
        }
        let fade = SwitchFade {
            from: self.chosen,
            to: now,
            start: playhead,
            len: node.switch_len,
            curve: node.switch_curve,
        };
        self.chosen = now;
        self.fade = Some(fade);
        Selection::Switch(fade)
    }

    /// Clips chosen by the element's conditional rules, or None if nothing applies.
    /// `latched` holds the parameter values read as the pass started, one per rule, if the
    /// element hears changes at the next pass (else it is empty and rules read `params`).
    fn evaluate_conditional(
        &self,
        node: &ElementNode,
        playhead: u64,
        params: &[ParamSlot],
        latched: &[f32],
    ) -> Option<ActiveMix> {
        let cc = node.conditional.as_ref()?;
        let matches = |index: usize| {
            // 24 random bits make a uniform draw in [0, 1) that f32 holds exactly.
            let chance = (mix(self.rng, self.loop_count, index as u32 + 1) >> 8) as f32
                / (1u32 << 24) as f32;
            let param = match latched.get(index) {
                Some(&value) => value,
                None => node
                    .rule_params
                    .get(index)
                    .and_then(|&slot| params.get(slot))
                    .map_or(0.0, |p| p.value),
            };
            cc.rules[index]
                .predicate
                .evaluate(playhead, self.loop_count, chance, param)
        };
        let n = node.clips.len;
        let valid = |clip: u32| (clip as usize) < n;
        let default = || {
            cc.default_clip
                .filter(|&c| valid(c))
                .map(|c| ActiveMix::single(c as usize))
        };
        match cc.strategy {
            ConditionalStrategy::FirstMatch => {
                for (index, rule) in cc.rules.iter().enumerate() {
                    if matches(index) && valid(rule.target_clip) {
                        return Some(ActiveMix::single(rule.target_clip as usize));
                    }
                }
                default()
            }
            ConditionalStrategy::Weighted | ConditionalStrategy::AllPass => {
                let mut mix = ActiveMix::empty();
                let mut total = 0.0f32;
                for (index, rule) in cc.rules.iter().enumerate() {
                    if matches(index) && valid(rule.target_clip) {
                        let w = if cc.strategy == ConditionalStrategy::AllPass {
                            1.0
                        } else {
                            rule.weight.max(0.0)
                        };
                        // Past the active-clip limit, only clips already playing gain.
                        if mix.add(rule.target_clip as usize, w) {
                            total += w;
                        }
                    }
                }
                if mix.len == 0 {
                    return default();
                }
                if total <= 0.0 {
                    return None;
                }
                for (_, w) in &mut mix.entries[..mix.len] {
                    *w /= total;
                }
                Some(mix)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::Clip;
    use serde_json::json;

    fn audio(frames: usize) -> Arc<AudioData> {
        Arc::new(AudioData::new("a", "a.wav", 48_000, vec![vec![0.0; frames]]).unwrap())
    }

    fn node(kind: ElementType, clips: usize, params: Option<serde_json::Value>) -> ElementNode {
        let mut element = Element::new(7, 0, kind, "e".into(), 0, 1000);
        for _ in 0..clips {
            element.add_clip(Clip::new(audio(100), 0));
        }
        element.set_behavior_params(params);
        ElementNode::build(
            &element,
            48_000,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut 0,
            &mut |_| ParamSlot::new(0, 0.0),
        )
    }

    /// Clip index chosen on each of `passes` passes through the element.
    fn choices(node: &ElementNode, passes: usize) -> Vec<usize> {
        let mut state = ElementState::new(1);
        (0..passes)
            .map(|_| {
                let pick = match state.select(node, 0, &[], &mut []) {
                    Selection::Clips(mix) => mix.entries[0].0,
                    _ => panic!("expected a single clip"),
                };
                state.select(node, 5000, &[], &mut []); // leave the element: the next entry is a new pass
                pick
            })
            .collect()
    }

    #[test]
    fn parameters_glide_at_their_own_speed_each_way() {
        let mut slot = ParamSlot::new(0, 0.0).with_speed(2.0, 4.0);
        slot.target = 1.0;
        slot.glide(0.25);
        assert_eq!(slot.value, 0.5);
        slot.glide(0.3);
        assert_eq!(slot.value, 1.0, "lands exactly, without overshooting");
        slot.target = 0.0;
        slot.glide(0.125);
        assert_eq!(slot.value, 0.5);
        let mut at_once = ParamSlot::new(0, 0.0);
        at_once.target = 3.0;
        at_once.glide(0.001);
        assert_eq!(at_once.value, 3.0, "speed 0 jumps");
    }

    #[test]
    fn sequential_advances_then_holds_the_last_clip() {
        let n = node(ElementType::Sequential, 3, None);
        assert_eq!(choices(&n, 5), [0, 1, 2, 2, 2]);
    }

    #[test]
    fn round_robin_wraps() {
        let n = node(ElementType::RoundRobin, 3, None);
        assert_eq!(choices(&n, 7), [0, 1, 2, 0, 1, 2, 0]);
    }

    #[test]
    fn random_never_repeats_immediately() {
        let n = node(ElementType::Random, 3, None);
        let picks = choices(&n, 50);
        assert!(picks.windows(2).all(|w| w[0] != w[1]), "{picks:?}");
    }

    #[test]
    fn shuffle_plays_every_clip_once_a_round() {
        let n = node(ElementType::Random, 5, Some(json!({ "shuffle": true })));
        let picks = choices(&n, 50);
        for round in picks.chunks(5) {
            let mut sorted = round.to_vec();
            sorted.sort();
            assert_eq!(sorted, [0, 1, 2, 3, 4], "{picks:?}");
        }
        assert!(
            picks.windows(2).all(|w| w[0] != w[1]),
            "not across rounds either"
        );
    }

    #[test]
    fn random_elements_play_every_clip_however_many() {
        let n = node(ElementType::Random, 100, Some(json!({ "shuffle": true })));
        let picks = choices(&n, 300);
        for round in picks.chunks(100) {
            let mut sorted = round.to_vec();
            sorted.sort();
            assert_eq!(sorted, (0..100).collect::<Vec<_>>());
        }
        assert!(picks.windows(2).all(|w| w[0] != w[1]));
        let n = node(ElementType::Random, 100, None);
        assert!(choices(&n, 300).iter().any(|&i| i >= 64));
    }

    #[test]
    fn shuffle_rounds_avoid_the_end_of_the_last_round() {
        let n = node(
            ElementType::Random,
            6,
            Some(json!({ "shuffle": true, "avoid_last": 3 })),
        );
        let picks = choices(&n, 300);
        for round in picks.chunks(6) {
            let mut sorted = round.to_vec();
            sorted.sort();
            assert_eq!(sorted, [0, 1, 2, 3, 4, 5], "{picks:?}");
        }
        for window in picks.windows(4) {
            assert!(!window[1..].contains(&window[0]), "{window:?} in {picks:?}");
        }
    }

    #[test]
    fn avoiding_the_last_three_of_five_never_repeats_within_three() {
        let n = node(ElementType::Random, 5, Some(json!({ "avoid_last": 3 })));
        let picks = choices(&n, 300);
        for window in picks.windows(4) {
            assert!(!window[1..].contains(&window[0]), "{window:?} in {picks:?}");
        }
        // Avoiding as many as there are clips still plays: the least recent comes back.
        let n = node(ElementType::Random, 2, Some(json!({ "avoid_last": 8 })));
        assert_eq!(
            choices(&n, 6).windows(2).filter(|w| w[0] == w[1]).count(),
            0
        );
    }

    #[test]
    fn weights_set_how_often_each_clip_plays() {
        // Repeats allowed by weighting needs more than two clips (the last is avoided):
        // weights 9, 1, 0 over three clips alternate 0 with 1, never 2.
        let n = node(
            ElementType::Random,
            3,
            Some(json!({ "weights": [9.0, 1.0, 0.0] })),
        );
        let picks = choices(&n, 200);
        assert!(!picks.contains(&2), "weight 0 never plays");
        // Four clips, 9:1:1:1, avoiding nothing but the last: clip 0 is chosen about 9 times
        // in 10 when it may be.
        let n = node(
            ElementType::Random,
            4,
            Some(json!({ "weights": [9.0, 1.0, 1.0, 1.0] })),
        );
        let picks = choices(&n, 2000);
        let zeros = picks.iter().filter(|&&p| p == 0).count();
        // Clip 0 can play at most every other pass; it takes nearly all of those.
        assert!(zeros > 850 && zeros <= 1000, "{zeros} of 2000");
    }

    #[test]
    fn beats_follow_the_tempo_markers() {
        use crate::cue::{TempoMarker, beats};
        let tempo = [
            TempoMarker {
                id: 1,
                position: 48_000,
                bpm: 120.0,
                beats_per_bar: 3,
                beat_unit: 4,
            },
            TempoMarker {
                id: 0,
                position: 1000,
                bpm: 60.0,
                beats_per_bar: 4,
                beat_unit: 4,
            },
        ];
        let laid: Vec<(u64, u32, u32)> = beats(&tempo, 48_000, 120_000)
            .iter()
            .map(|b| (b.position, b.bar, b.beat))
            .collect();
        assert_eq!(
            laid,
            [
                // 60 BPM from 1000: one beat; the next marker cuts the bar short.
                (1000, 1, 1),
                // 120 BPM in 3/4 from 48000: a new bar, beats every 24000.
                (48_000, 2, 1),
                (72_000, 2, 2),
                (96_000, 2, 3),
            ]
        );
        // A decimal tempo keeps its beats where they belong, not drifting with rounding.
        let odd = [TempoMarker {
            id: 0,
            position: 0,
            bpm: 97.3,
            beats_per_bar: 7,
            beat_unit: 8,
        }];
        let laid = beats(&odd, 48_000, 48_000 * 60);
        assert_eq!(laid.len(), 98, "97.3 beats in a minute, from beat 0");
        let last = laid.last().unwrap();
        assert_eq!(
            last.position,
            (97.0 * 60.0 * 48_000.0 / 97.3_f64).round() as u64
        );
        assert_eq!((last.bar, last.beat), (97 / 7 + 1, 97 % 7 + 1));
    }

    #[test]
    fn the_nearest_beat_is_the_nearest_of_the_beats() {
        use crate::cue::{TempoMarker, beats, nearest_beat};
        let tempo = [
            TempoMarker {
                id: 0,
                position: 1000,
                bpm: 97.3,
                beats_per_bar: 7,
                beat_unit: 8,
            },
            TempoMarker {
                id: 1,
                position: 200_000,
                bpm: 1440.0,
                beats_per_bar: 3,
                beat_unit: 4,
            },
        ];
        let laid = beats(&tempo, 48_000, 2_000_000);
        for bars in [false, true] {
            let points: Vec<u64> = laid
                .iter()
                .filter(|b| !bars || b.beat == 1)
                .map(|b| b.position)
                .collect();
            for position in (0..1_900_000).step_by(997) {
                let expected = points
                    .iter()
                    .copied()
                    .min_by_key(|&p| (p.abs_diff(position), p))
                    .unwrap();
                assert_eq!(
                    nearest_beat(&tempo, 48_000, position, bars),
                    Some(expected),
                    "at {position}, bars {bars}"
                );
            }
        }
        assert_eq!(nearest_beat(&[], 48_000, 5, false), None);
    }

    #[test]
    fn extreme_tempos_lay_out_finitely() {
        use crate::cue::{TempoMarker, beats};
        let at = |bpm: f64| {
            [TempoMarker {
                id: 0,
                position: 1,
                bpm,
                beats_per_bar: 4,
                beat_unit: 4,
            }]
        };
        // So slow the second beat is past the end of time: one beat.
        let slow = beats(&at(1e-15), 48_000, u64::MAX);
        assert_eq!(slow.iter().map(|b| b.position).collect::<Vec<_>>(), [1]);
        // So fast beats would fall within one sample: one a sample.
        let fast = beats(&at(1e300), 48_000, 11);
        assert_eq!(fast.len(), 10);
    }

    #[test]
    fn staying_inside_the_element_is_one_pass() {
        let n = node(ElementType::RoundRobin, 3, None);
        let mut state = ElementState::new(1);
        for pos in [0, 100, 500, 999] {
            state.select(&n, pos, &[], &mut []);
        }
        assert_eq!(state.current_index, 0);
        assert_eq!(state.loop_count, 0);
    }

    #[test]
    fn conditional_first_match_by_priority() {
        let n = node(
            ElementType::Conditional,
            3,
            Some(json!({
                "strategy": "FirstMatch",
                "default_clip": 0,
                "switch_fade_ms": 0,
                "rules": [
                    {"target_clip": 1, "priority": 1, "predicate": {"kind": "Always"}},
                    {"target_clip": 2, "priority": 0,
                     "predicate": {"kind": "PlayheadRange", "start": 0, "end": 200}}
                ]
            })),
        );
        let mut state = ElementState::new(1);
        let pick = |state: &mut ElementState, pos| match state.select(&n, pos, &[], &mut []) {
            Selection::Clips(mix) => mix.entries[0].0,
            _ => panic!(),
        };
        assert_eq!(pick(&mut state, 150), 2, "priority 0 rule matches first");
        assert_eq!(
            pick(&mut state, 250),
            1,
            "outside its range the next rule wins"
        );
    }

    #[test]
    fn conditional_weighted_mixes_matching_rules() {
        let mix_of = |targets: &[u32]| {
            let rules: Vec<_> = targets
                .iter()
                .map(|t| json!({"target_clip": t, "weight": 1.0, "predicate": {"kind": "Always"}}))
                .collect();
            let n = node(
                ElementType::Conditional,
                6,
                Some(json!({"strategy": "Weighted", "rules": rules})),
            );
            let mut state = ElementState::new(1);
            let Selection::Clips(mix) = state.select(&n, 0, &[], &mut []) else {
                panic!()
            };
            let total: f32 = mix.entries[..mix.len].iter().map(|e| e.1).sum();
            assert!((total - 1.0).abs() < 1e-6);
            mix
        };
        let mix = mix_of(&[0, 1, 2, 3, 4, 5]);
        assert_eq!(mix.len, MAX_ACTIVE_CLIPS, "capped at the active-clip limit");
        // Two rules for one clip: the clip once, with both weights, even past the limit.
        let mix = mix_of(&[0, 1, 0, 2, 3, 4, 1]);
        assert_eq!(mix.len, MAX_ACTIVE_CLIPS);
        assert_eq!(mix.weight_of(0), Some(2.0 / 6.0));
        assert_eq!(mix.weight_of(1), Some(2.0 / 6.0));
        assert_eq!(mix.weight_of(4), None);
    }

    /// Clip chosen on each of `passes` passes by a FirstMatch element whose only rule is a
    /// 50% RandomChance for clip 1 (clip 0 otherwise).
    fn coin_flips(seed: u32, passes: usize) -> Vec<usize> {
        let n = node(
            ElementType::Conditional,
            2,
            Some(json!({
                "default_clip": 0,
                "rules": [{"target_clip": 1,
                           "predicate": {"kind": "RandomChance", "probability": 0.5}}]
            })),
        );
        let mut state = ElementState::new(seed);
        (0..passes)
            .map(|_| {
                let pick = |state: &mut ElementState, pos| match state.select(&n, pos, &[], &mut [])
                {
                    Selection::Clips(mix) => mix.entries[0].0,
                    _ => panic!("expected a single clip"),
                };
                let first = pick(&mut state, 0);
                for pos in [10, 500, 999] {
                    assert_eq!(pick(&mut state, pos), first, "a draw holds for the pass");
                }
                state.select(&n, 5000, &[], &mut []);
                first
            })
            .collect()
    }

    #[test]
    fn random_chance_draws_once_per_pass_and_differs_by_seed() {
        let a = coin_flips(1, 200);
        let ones = a.iter().filter(|&&c| c == 1).count();
        assert!((60..=140).contains(&ones), "about half: {ones}");
        assert_ne!(a, coin_flips(2, 200), "another seed makes other choices");
    }

    #[test]
    fn reset_changes_the_random_choices() {
        let n = node(ElementType::Random, 5, None);
        let mut state = ElementState::new(1);
        let run = |state: &mut ElementState| -> Vec<usize> {
            (0..40)
                .map(|_| {
                    let Selection::Clips(mix) = state.select(&n, 0, &[], &mut []) else {
                        panic!()
                    };
                    state.select(&n, 5000, &[], &mut []);
                    mix.entries[0].0
                })
                .collect()
        };
        let first = run(&mut state);
        state.reset();
        assert_ne!(first, run(&mut state));
    }

    #[test]
    fn external_param_rules_follow_the_parameter() {
        let mut element = Element::new(7, 0, ElementType::Conditional, "e".into(), 0, 1000);
        for _ in 0..2 {
            element.add_clip(Clip::new(audio(100), 0));
        }
        element.set_behavior_params(Some(json!({
            "default_clip": 0,
            "switch_fade_ms": 0,
            "rules": [{"target_clip": 1, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Ge", "value": 0.5}}]
        })));
        let mut params = Vec::new();
        let n = ElementNode::build(
            &element,
            48_000,
            &mut Vec::new(),
            &mut params,
            &mut 0,
            &mut |key| {
                assert_eq!(key, "tension");
                ParamSlot::new(42, 0.0)
            },
        );
        assert_eq!(params, [ParamSlot::new(42, 0.0)]);
        let mut state = ElementState::new(1);
        let mut pick = |params: &[ParamSlot]| match state.select(&n, 0, params, &mut []) {
            Selection::Clips(mix) => mix.entries[0].0,
            _ => panic!(),
        };
        assert_eq!(pick(&params), 0);
        assert_eq!(pick(&[ParamSlot::new(42, 0.5)]), 1);
        assert_eq!(pick(&[ParamSlot::new(42, 0.49)]), 0);
    }

    #[test]
    fn rule_standings_agree_with_what_plays() {
        use crate::element::{FallbackStanding as F, RuleStanding as R};
        let mut element = Element::new(7, 0, ElementType::Conditional, "e".into(), 0, 1000);
        for _ in 0..3 {
            element.add_clip(Clip::new(audio(100), 0));
        }
        // Tried in priority order: 2 (undecided), 3 (no clip 7), 4 (never), 0, then 1.
        element.set_behavior_params(Some(json!({
            "strategy": "FirstMatch",
            "switch_fade_ms": 0,
            "rules": [
                {"target_clip": 1, "priority": 1, "predicate":
                    {"kind": "ExternalParamCmp", "key": "tension", "op": "Ge", "value": 0.5}},
                {"target_clip": 2, "priority": 2, "predicate": {"kind": "Always"}},
                {"target_clip": 0, "predicate": {"kind": "PlayheadRange", "start": 0, "end": 200}},
                {"target_clip": 7, "predicate": {"kind": "Always"}},
                {"target_clip": 1, "predicate": {"kind": "RandomChance", "probability": 0.0}}
            ]
        })));
        let rules = element.conditional().unwrap();
        let mut params = Vec::new();
        let n = ElementNode::build(
            &element,
            48_000,
            &mut Vec::new(),
            &mut params,
            &mut 0,
            &mut |_| ParamSlot::new(0, 0.0),
        );
        let mut state = ElementState::new(1);
        let mut pick = |playhead, tension: f32| match state.select(
            &n,
            playhead,
            &[ParamSlot::new(0, tension)],
            &mut [],
        ) {
            Selection::Clips(mix) => mix.entries[0].0,
            _ => panic!(),
        };

        let (standings, fallback) = rules.standings(|_| 0.7, 3);
        assert_eq!(
            standings,
            [
                R::PlaysUnlessEarlier,
                R::Outranked,
                R::DecidedInPlay,
                R::NoClip,
                R::Fails
            ]
        );
        assert_eq!(fallback, F::Unused);
        assert_eq!(
            pick(150, 0.7),
            0,
            "the undecided rule holds, and is tried first"
        );
        assert_eq!(pick(250, 0.7), 1, "it does not: the parameter rule plays");

        let (standings, _) = rules.standings(|_| 0.2, 3);
        assert_eq!(standings[..2], [R::Fails, R::PlaysUnlessEarlier]);
        assert_eq!(pick(250, 0.2), 2);

        // A mix holds at most `MAX_ACTIVE_CLIPS` clips, though a rule for a clip already in
        // it plays too; with nothing holding, the fallback plays.
        let always: Vec<_> = [0, 1, 2, 3, 4, 0]
            .iter()
            .map(|i| json!({"target_clip": i, "predicate": {"kind": "Always"}}))
            .collect();
        let mix = crate::element::CompiledConditional::from_params(
            &json!({"strategy": "AllPass", "rules": always}),
        );
        let (standings, fallback) = mix.standings(|_| 0.0, 6);
        assert_eq!(
            standings,
            [
                R::Plays,
                R::Plays,
                R::Plays,
                R::Plays,
                R::Outranked,
                R::Plays
            ]
        );
        assert_eq!(fallback, F::Unused);
        // After a rule sure to match comes first, nothing later can play; a remainder as
        // large as its modulo never comes up.
        let first = crate::element::CompiledConditional::from_params(&json!({"rules": [
            {"target_clip": 0, "predicate": {"kind": "Always"}},
            {"target_clip": 1, "predicate": {"kind": "PlayheadRange", "start": 0, "end": 200}},
            {"target_clip": 2, "predicate": {"kind": "LoopCountModulo", "modulo": 3, "equals": 3}}
        ]}));
        assert_eq!(
            first.standings(|_| 0.0, 3).0,
            [R::Plays, R::Unreached, R::Fails]
        );
        let none = crate::element::CompiledConditional::from_params(&json!({"rules": [
            {"target_clip": 1, "predicate": {"kind": "ExternalParamCmp", "key": "x", "op": "Gt", "value": 1.0}}
        ]}));
        assert_eq!(none.standings(|_| 0.0, 3), (vec![R::Fails], F::Plays));
    }

    #[test]
    fn crossfade_weights_sum_to_one_and_move_between_clips() {
        let n = node(ElementType::Crossfade, 3, None);
        for pos in (0..1000).step_by(37) {
            let w: Vec<f32> = (0..3).map(|k| n.crossfade_weight(k, 3, pos)).collect();
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{pos}: {w:?}");
        }
        assert_eq!(n.crossfade_weight(0, 3, 0), 1.0);
        assert!((n.crossfade_weight(1, 3, 333) - 1.0).abs() < 0.01);
        assert!(n.crossfade_weight(0, 3, 100) > n.crossfade_weight(0, 3, 200));
    }

    #[test]
    fn equal_power_crossfade_keeps_power_constant() {
        let n = node(
            ElementType::Crossfade,
            2,
            Some(json!({"curve": "EqualPower"})),
        );
        for pos in (0..1000).step_by(41) {
            let p: f32 = (0..2).map(|k| n.crossfade_weight(k, 2, pos).powi(2)).sum();
            assert!((p - 1.0).abs() < 1e-5, "{pos}: power {p}");
        }
    }

    /// A one-layer cue holding a Conditional element (frames 0 to 4800) with two constant
    /// clips, 1.0 and 0.5, choosing the second while "tension" is above 0.5.
    fn switching_graph(switch: serde_json::Value) -> Box<CueGraph> {
        let mut cue = crate::Cue::new(0, "c".into(), 48_000);
        let mut layer = crate::Layer::new(0, "l".into());
        let mut element = Element::new(0, 0, ElementType::Conditional, "e".into(), 0, 4800);
        for level in [1.0, 0.5] {
            let data = AudioData::new("a", "a.wav", 48_000, vec![vec![level; 4800]]).unwrap();
            element.add_clip(Clip::new(Arc::new(data), 0));
        }
        let mut params = json!({
            "default_clip": 0,
            "rules": [{"target_clip": 1, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]
        });
        for (key, value) in switch.as_object().unwrap() {
            params[key] = value.clone();
        }
        element.set_behavior_params(Some(params));
        layer.add_element(element);
        cue.add_layer(layer);
        CueGraph::build((0, 0), &cue, 1, &mut |_| ParamSlot::new(0, 0.0))
    }

    /// The left channel of `frames` frames rendered from `start`.
    fn play(graph: &mut CueGraph, start: u64, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        let mut bus = vec![0.0; frames * 2];
        graph.render(start, &mut out, &mut bus, 48_000, &mut |_, _| {});
        out.iter().step_by(2).copied().collect()
    }

    #[test]
    fn a_change_of_clip_crossfades_without_a_step() {
        // 10 ms linear: 480 frames from one level to the other.
        let mut graph = switching_graph(json!({"switch_fade_ms": 10, "switch_curve": "Linear"}));
        assert!(play(&mut graph, 0, 256).iter().all(|&s| s == 1.0));
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        let mut out = play(&mut graph, 256, 256);
        out.extend(play(&mut graph, 512, 512));
        assert!((out[0] - 1.0).abs() < 1e-6, "starts where it was");
        assert!((out[240] - 0.75).abs() < 1e-3, "halfway: {}", out[240]);
        assert!(
            out[480..].iter().all(|&s| s == 0.5),
            "then the new clip alone"
        );
        let steps = out.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(steps.fold(0.0f32, f32::max) <= 0.5 / 480.0 + 1e-6);
        assert!(out.windows(2).all(|w| w[1] <= w[0]), "moves one way");
    }

    #[test]
    fn a_change_during_a_fade_waits_for_it() {
        let mut graph = switching_graph(json!({"switch_fade_ms": 10, "switch_curve": "Linear"}));
        play(&mut graph, 0, 256);
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        play(&mut graph, 256, 128);
        graph.set_param(0, 0.0, true, &mut |_, _, _| {});
        let out = play(&mut graph, 384, 512);
        // The first fade (256 to 736) carries on down to 0.5; the way back starts with the
        // next block.
        let bottom = 736 - 384;
        assert!(out[..bottom].windows(2).all(|w| w[1] <= w[0]));
        assert!(out[bottom..].iter().all(|&s| s == 0.5));
        let back = play(&mut graph, 896, 512);
        assert_eq!(back[0], 0.5);
        assert!(
            back[1] > 0.5 && back[479] < 1.0 && back[480] == 1.0,
            "then back up"
        );
    }

    #[test]
    fn a_clip_in_both_choices_moves_straight_between_its_weights() {
        // Clip 0 plays in both choices: equal power on the same sound would bump the level.
        let mut graph = switching_graph(json!({
            "strategy": "Weighted",
            "switch_fade_ms": 10,
            "rules": [
                {"target_clip": 0, "predicate": {"kind": "Always"}},
                {"target_clip": 1, "predicate":
                    {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}
            ]
        }));
        play(&mut graph, 0, 256);
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        let out = play(&mut graph, 256, 512);
        // Before: clip 0 alone (1.0). After: clips 0 and 1 weighted equally (0.75).
        assert!(out.windows(2).all(|w| w[1] <= w[0] + 1e-6), "no bump");
        assert!((out[500] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn at_the_next_pass_a_change_waits_for_the_loop() {
        let mut graph = switching_graph(json!({"switch_on": "NextPass"}));
        play(&mut graph, 0, 256);
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        assert!(
            play(&mut graph, 256, 2000).iter().all(|&s| s == 1.0),
            "held"
        );
        graph.wrap();
        assert!(
            play(&mut graph, 0, 256).iter().all(|&s| s == 0.5),
            "heard next pass"
        );
    }

    #[test]
    fn zero_length_switches_cut() {
        let mut graph = switching_graph(json!({"switch_fade_ms": 0}));
        play(&mut graph, 0, 256);
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        assert!(play(&mut graph, 256, 256).iter().all(|&s| s == 0.5));
    }

    /// A one-layer cue holding a Sequential element (frames 1000 to 2000) with three
    /// constant clips, 1.0, 0.5 and 0.25.
    fn sequential_graph() -> Box<CueGraph> {
        let mut cue = crate::Cue::new(0, "c".into(), 48_000);
        let mut layer = crate::Layer::new(0, "l".into());
        let mut element = Element::new(0, 0, ElementType::Sequential, "e".into(), 1000, 1000);
        for level in [1.0, 0.5, 0.25] {
            let data = AudioData::new("a", "a.wav", 48_000, vec![vec![level; 1000]]).unwrap();
            element.add_clip(Clip::new(Arc::new(data), 0));
        }
        layer.add_element(element);
        cue.add_layer(layer);
        CueGraph::build((0, 0), &cue, 1, &mut |_| ParamSlot::new(0, 0.0))
    }

    #[test]
    fn an_element_first_reached_after_a_wrap_or_seek_plays_its_first_clip() {
        let mut graph = sequential_graph();
        play(&mut graph, 0, 256);
        graph.wrap();
        assert_eq!(play(&mut graph, 1000, 8)[0], 1.0, "after a wrap");
        let mut graph = sequential_graph();
        let mut passes = Vec::new();
        graph.seek(1500, &mut |_, activity| passes.push(activity.pass));
        assert_eq!(play(&mut graph, 1500, 8)[0], 1.0, "after a seek");
        assert_eq!(passes, [1], "the seek starts its first pass");
        // Seeking within the pass keeps its clip; the next entry moves on.
        graph.seek(1200, &mut |_, _| {});
        assert_eq!(play(&mut graph, 1200, 8)[0], 1.0);
        graph.seek(0, &mut |_, _| {});
        assert_eq!(play(&mut graph, 1000, 8)[0], 0.5);
    }

    #[test]
    fn a_seek_into_a_random_element_chooses_at_random() {
        let n = node(ElementType::Random, 4, None);
        let mut state = ElementState::new(1);
        state.land(&n, 10);
        state.select(&n, 10, &[], &mut []);
        assert_eq!(state.history.recent_len, 1, "the first pass drew a clip");
        assert_eq!(state.loop_count, 0);
    }

    #[test]
    fn a_seek_into_a_conditional_element_cuts_to_its_choice() {
        let mut graph = switching_graph(json!({"switch_fade_ms": 10, "switch_curve": "Linear"}));
        graph.set_param(0, 1.0, true, &mut |_, _, _| {});
        graph.seek(100, &mut |_, _| {});
        assert!(
            play(&mut graph, 100, 256).iter().all(|&s| s == 0.5),
            "no fade in from silence"
        );
        // Seeking within the pass reads the parameter afresh, and cuts too.
        graph.set_param(0, 0.0, true, &mut |_, _, _| {});
        graph.seek(1000, &mut |_, _| {});
        assert!(play(&mut graph, 1000, 256).iter().all(|&s| s == 1.0));
    }

    /// A cue with markers "a" at 100 and "b" at 400, and `setup` applied.
    fn timeline_graph(setup: impl FnOnce(&mut crate::Cue)) -> Box<CueGraph> {
        let mut cue = crate::Cue::new(0, "c".into(), 48_000);
        for (id, (name, position)) in [("a", 100), ("b", 400)].into_iter().enumerate() {
            cue.markers.push(crate::Marker {
                id: id as u64,
                name: name.into(),
                position,
            });
        }
        setup(&mut cue);
        CueGraph::build((0, 0), &cue, 1, &mut |_| ParamSlot::new(0, 0.0))
    }

    #[test]
    fn a_jump_to_a_missing_marker_never_happens() {
        let graph = timeline_graph(|cue| {
            let mut jump = crate::Jump::new(0, 0, 1000);
            jump.to = crate::JumpTo::Marker("nowhere".into());
            cue.jumps.push(jump);
        });
        assert_eq!(graph.next_jump(0), None);
        assert_eq!(graph.jump_at(1000), None);
    }
}
