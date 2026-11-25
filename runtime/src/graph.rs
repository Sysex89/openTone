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
use crate::element::element::{CompiledConditional, ConditionalStrategy};
use crate::element::{CrossfadeCurve, Element, ElementType};
use crate::{BankId, Cue, CueId};

/// Most clips an element can play at once (Conditional Weighted/AllPass).
pub const MAX_ACTIVE_CLIPS: usize = 4;

/// Time constant of the layer gain smoothing, in seconds. Volume, pan, mute and solo changes
/// glide over a few milliseconds instead of stepping, which would click.
const GAIN_SMOOTHING_SECONDS: f32 = 0.005;

pub struct CueGraph {
    pub(crate) key: (BankId, CueId),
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
}

struct LayerNode {
    /// Gains to glide towards (zero when muted or soloed out).
    target: [f32; 2],
    elements: Span,
}

struct ElementNode {
    id: u64,
    kind: ElementType,
    start: u64,
    end: u64,
    clips: Span,
    conditional: Option<CompiledConditional>,
    curve: CrossfadeCurve,
}

struct ClipNode {
    /// Timeline position of the clip's first frame.
    start: u64,
    /// Timeline end (exclusive), cut off at the element's end.
    end: u64,
    data: Arc<AudioData>,
    gain: f32,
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
    pub(crate) fn build(key: (BankId, CueId), cue: &Cue) -> Box<Self> {
        let any_solo = cue.layers.iter().any(|l| l.solo);
        let mut layers = Vec::with_capacity(cue.layers.len());
        let mut elements = Vec::new();
        let mut clips = Vec::new();
        for layer in &cue.layers {
            let first = elements.len();
            for element in &layer.elements {
                elements.push(ElementNode::build(element, &mut clips));
            }
            layers.push(LayerNode {
                target: if layer.is_audible(any_solo) {
                    layer.gains()
                } else {
                    [0.0; 2]
                },
                elements: Span {
                    first,
                    len: elements.len() - first,
                },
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
        Box::new(Self {
            key,
            loop_range,
            element_states: elements.iter().map(|e| ElementState::new(e.id)).collect(),
            layer_gains: layers.iter().map(|l| l.target).collect(),
            layers: layers.into(),
            elements: elements.into(),
            clips: clips.into(),
            element_index: element_index.into(),
            layer_index: layer_index.into(),
        })
    }

    /// Continue playback where `old` (an earlier graph of the same cue) left off: copy the
    /// playback state of every element and layer that still exists.
    pub(crate) fn adopt_state(&mut self, old: &CueGraph) {
        for &(id, i) in self.element_index.iter() {
            if let Ok(j) = old.element_index.binary_search_by_key(&id, |e| e.0) {
                self.element_states[i] = old.element_states[old.element_index[j].1];
            }
        }
        for &(id, i) in self.layer_index.iter() {
            if let Ok(j) = old.layer_index.binary_search_by_key(&id, |l| l.0) {
                self.layer_gains[i] = old.layer_gains[old.layer_index[j].1];
            }
        }
    }

    /// Back to the start: every element forgets its passes, gains jump to their targets.
    pub(crate) fn reset(&mut self) {
        self.element_states.iter_mut().for_each(ElementState::reset);
        self.settle_gains();
    }

    /// Jump layer gains to their targets. Gains only need to glide while audio is playing.
    pub(crate) fn settle_gains(&mut self) {
        for (gain, layer) in self.layer_gains.iter_mut().zip(self.layers.iter()) {
            *gain = layer.target;
        }
    }

    /// The playhead jumped to `position` (seek).
    pub(crate) fn seek(&mut self, position: u64) {
        for (state, node) in self.element_states.iter_mut().zip(self.elements.iter()) {
            state.reset_to_position(node, position);
        }
    }

    /// The loop wrapped to `position`: every element starts a new pass when next entered.
    pub(crate) fn wrap(&mut self, position: u64) {
        for (state, node) in self.element_states.iter_mut().zip(self.elements.iter()) {
            state.reset_to_position(node, position);
            state.pass_active = false;
        }
    }

    /// Mix `out.len() / 2` frames starting at timeline position `start` into `out`
    /// (interleaved stereo). `bus` is scratch space at least as long as `out`. `sample_rate`
    /// sets the gain smoothing speed.
    pub(crate) fn render(
        &mut self,
        start: u64,
        out: &mut [f32],
        bus: &mut [f32],
        sample_rate: u32,
    ) {
        let frames = out.len() / 2;
        let end = start + frames as u64;
        let bus = &mut bus[..out.len()];
        let smoothing = 1.0 - (-1.0 / (GAIN_SMOOTHING_SECONDS * sample_rate.max(1) as f32)).exp();
        let Self {
            layers,
            elements,
            clips,
            element_states,
            layer_gains,
            ..
        } = self;
        for (layer, gain) in layers.iter().zip(layer_gains.iter_mut()) {
            // A layer that is silent and staying silent still advances its elements' passes,
            // so behaviors keep their place, but renders nothing.
            let silent = *gain == [0.0; 2] && layer.target == [0.0; 2];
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
                let selection = element_states[i].select(node, eval_at);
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
                }
            }
            if !silent {
                mix_layer(out, bus, gain, layer.target, smoothing);
            }
        }
    }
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
    fn build(element: &Element, clips: &mut Vec<ClipNode>) -> Self {
        let first = clips.len();
        let end = element.end_samples();
        for clip in &element.clips {
            let start = element
                .start_time_samples
                .saturating_add(clip.element_offset_samples);
            clips.push(ClipNode {
                start,
                end: start.saturating_add(clip.len_samples()).min(end),
                data: clip.data.clone(),
                gain: clip.gain,
            });
        }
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
            curve: element.crossfade_curve(),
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
        match self.curve {
            CrossfadeCurve::Linear => linear,
            CrossfadeCurve::EqualPower => (linear * std::f32::consts::FRAC_PI_2).sin(),
        }
    }
}

impl ClipNode {
    /// Add the part of this clip inside `[start, start + bus frames)` to `bus`, scaled by the
    /// clip gain and `weight(timeline position)`.
    fn render(&self, start: u64, bus: &mut [f32], weight: impl Fn(u64) -> f32) {
        let end = start + (bus.len() / 2) as u64;
        let from = self.start.max(start);
        let to = self.end.min(end);
        if from >= to {
            return;
        }
        let src = (from - self.start) as usize;
        let n = (to - from) as usize;
        let dst = (from - start) as usize;
        let left = &self.data.output_channel(0)[src..src + n];
        let right = &self.data.output_channel(1)[src..src + n];
        let out = &mut bus[dst * 2..(dst + n) * 2];
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let g = self.gain * weight(from + i as u64);
            frame[0] += left[i] * g;
            frame[1] += right[i] * g;
        }
    }
}

/// Which clips an element plays for the current segment.
enum Selection {
    Silent,
    /// Clip indices within the element, with weights.
    Clips(ActiveMix),
    /// Every clip, weighted by position (Crossfade).
    Crossfade,
}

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
    /// xorshift state for RandomChance rules. Survives resets.
    rng: u32,
}

impl ElementState {
    fn new(element_id: u64) -> Self {
        Self {
            current_index: 0,
            loop_count: 0,
            pass_active: false,
            has_played: false,
            // Any non-zero seed works for xorshift; vary it per element.
            rng: (0x1234_5678 ^ (element_id as u32).wrapping_mul(0x9E37_79B9)) | 1,
        }
    }

    fn reset(&mut self) {
        *self = Self {
            rng: self.rng,
            ..Self::new(0)
        };
    }

    /// Update pass state for a seek. Landing inside the element counts as being in (and having
    /// played) the current pass, so the clip choice does not change; landing outside means the
    /// next entry starts a new pass.
    fn reset_to_position(&mut self, node: &ElementNode, position: u64) {
        if node.contains(position) {
            self.pass_active = true;
            self.has_played = true;
        } else {
            self.pass_active = false;
        }
    }

    /// Track entering/leaving the element. Returns whether `playhead` is inside it.
    fn update_pass(&mut self, node: &ElementNode, playhead: u64) -> bool {
        if !node.contains(playhead) {
            self.pass_active = false;
            return false;
        }
        if !self.pass_active {
            self.pass_active = true;
            if self.has_played {
                self.loop_count = self.loop_count.wrapping_add(1);
                self.advance(node);
            }
            self.has_played = true;
        }
        true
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
            ElementType::Random => {
                if n == 1 {
                    self.current_index = 0;
                    return;
                }
                // Hash-based pseudo-random, never repeating the clip that just played.
                let base = (self.loop_count as usize).wrapping_mul(1_103_515_245)
                    ^ (node.id as usize).wrapping_mul(12_345);
                let mut candidate = base % n;
                if candidate == self.current_index {
                    candidate = (candidate + 1) % n;
                }
                self.current_index = candidate;
            }
            ElementType::Conditional | ElementType::Crossfade => {}
        }
    }

    fn select(&mut self, node: &ElementNode, playhead: u64) -> Selection {
        let n = node.clips.len;
        if n == 0 || !self.update_pass(node, playhead) {
            return Selection::Silent;
        }
        match node.kind {
            ElementType::Crossfade if n >= 2 => Selection::Crossfade,
            ElementType::Conditional => Selection::Clips(
                self.evaluate_conditional(node, playhead)
                    .unwrap_or_else(|| ActiveMix::single(0)),
            ),
            _ => Selection::Clips(ActiveMix::single(self.current_index.min(n - 1))),
        }
    }

    /// Clips chosen by the element's conditional rules, or None if nothing applies.
    fn evaluate_conditional(&mut self, node: &ElementNode, playhead: u64) -> Option<ActiveMix> {
        let cc = node.conditional.as_ref()?;
        let n = node.clips.len;
        let valid = |clip: u32| (clip as usize) < n;
        let default = || {
            cc.default_clip
                .filter(|&c| valid(c))
                .map(|c| ActiveMix::single(c as usize))
        };
        match cc.strategy {
            ConditionalStrategy::FirstMatch => {
                for rule in &cc.rules {
                    if rule
                        .predicate
                        .evaluate(playhead, self.loop_count, &mut self.rng)
                        && valid(rule.target_clip)
                    {
                        return Some(ActiveMix::single(rule.target_clip as usize));
                    }
                }
                default()
            }
            ConditionalStrategy::Weighted | ConditionalStrategy::AllPass => {
                let mut mix = ActiveMix::empty();
                let mut total = 0.0f32;
                for rule in &cc.rules {
                    if rule
                        .predicate
                        .evaluate(playhead, self.loop_count, &mut self.rng)
                        && valid(rule.target_clip)
                    {
                        let w = if cc.strategy == ConditionalStrategy::AllPass {
                            1.0
                        } else {
                            rule.weight.max(0.0)
                        };
                        if !mix.push(rule.target_clip as usize, w) {
                            break;
                        }
                        total += w;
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
        ElementNode::build(&element, &mut Vec::new())
    }

    /// Clip index chosen on each of `passes` passes through the element.
    fn choices(node: &ElementNode, passes: usize) -> Vec<usize> {
        let mut state = ElementState::new(node.id);
        (0..passes)
            .map(|_| {
                let pick = match state.select(node, 0) {
                    Selection::Clips(mix) => mix.entries[0].0,
                    _ => panic!("expected a single clip"),
                };
                state.select(node, 5000); // leave the element: the next entry is a new pass
                pick
            })
            .collect()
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
    fn staying_inside_the_element_is_one_pass() {
        let n = node(ElementType::RoundRobin, 3, None);
        let mut state = ElementState::new(n.id);
        for pos in [0, 100, 500, 999] {
            state.select(&n, pos);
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
                "rules": [
                    {"target_clip": 1, "priority": 1, "predicate": {"kind": "Always"}},
                    {"target_clip": 2, "priority": 0,
                     "predicate": {"kind": "PlayheadRange", "start": 0, "end": 200}}
                ]
            })),
        );
        let mut state = ElementState::new(n.id);
        let pick = |state: &mut ElementState, pos| match state.select(&n, pos) {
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
        let rules: Vec<_> = (0..6)
            .map(|i| json!({"target_clip": i % 3, "weight": 1.0, "predicate": {"kind": "Always"}}))
            .collect();
        let n = node(
            ElementType::Conditional,
            3,
            Some(json!({"strategy": "Weighted", "rules": rules})),
        );
        let mut state = ElementState::new(n.id);
        let Selection::Clips(mix) = state.select(&n, 0) else {
            panic!()
        };
        assert_eq!(mix.len, MAX_ACTIVE_CLIPS, "capped at the active-clip limit");
        let total: f32 = mix.entries.iter().map(|e| e.1).sum();
        assert!((total - 1.0).abs() < 1e-6);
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
}
