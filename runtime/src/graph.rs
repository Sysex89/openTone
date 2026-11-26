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
use crate::element::element::{CompiledConditional, CompiledPredicate, ConditionalStrategy};
use crate::element::{CrossfadeCurve, Element, ElementType};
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
    /// `(parameter id, value)` for each engine parameter the cue's conditional rules read.
    params: Box<[(u32, f32)]>,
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
    /// For each conditional rule, the index in `CueGraph::params` of the parameter it reads
    /// (`NO_PARAM` for rules that read none).
    rule_params: Box<[usize]>,
    curve: CrossfadeCurve,
}

const NO_PARAM: usize = usize::MAX;

struct ClipNode {
    /// Timeline position of the clip's first frame.
    start: u64,
    /// Timeline end (exclusive), cut off at the element's end.
    end: u64,
    /// `None` while the clip's bank is unloaded: the clip is silent.
    data: Option<Arc<AudioData>>,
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
    ///
    /// `seed` makes this graph's random choices differ from any other's. `resolve` maps an
    /// engine parameter name to its ID and current value.
    pub(crate) fn build(
        key: (BankId, CueId),
        cue: &Cue,
        seed: u64,
        resolve: &mut dyn FnMut(&str) -> (u32, f32),
    ) -> Box<Self> {
        let any_solo = cue.layers.iter().any(|l| l.solo);
        let mut layers = Vec::with_capacity(cue.layers.len());
        let mut elements = Vec::new();
        let mut clips = Vec::new();
        let mut params = Vec::new();
        for layer in &cue.layers {
            let first = elements.len();
            for element in &layer.elements {
                elements.push(ElementNode::build(
                    element,
                    &mut clips,
                    &mut params,
                    resolve,
                ));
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
            element_states: elements
                .iter()
                .map(|e| ElementState::new(mix(seed as u32, (seed >> 32) as u32, e.id as u32)))
                .collect(),
            layer_gains: layers.iter().map(|l| l.target).collect(),
            layers: layers.into(),
            elements: elements.into(),
            clips: clips.into(),
            element_index: element_index.into(),
            layer_index: layer_index.into(),
            params: params.into(),
        })
    }

    /// Set the value of engine parameter `id`, if this cue reads it.
    pub(crate) fn set_param(&mut self, id: u32, value: f32) {
        if let Some(slot) = self.params.iter_mut().find(|p| p.0 == id) {
            slot.1 = value;
        }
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
            ..
        } = self;
        for (state, node) in element_states.iter_mut().zip(elements.iter()) {
            state.pass_active = false;
            if node.contains(playhead) {
                let selection = state.select(node, playhead, params);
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
            ..
        } = self;
        for (state, node) in element_states.iter_mut().zip(elements.iter()) {
            state.reset_to_position(node, position);
            let selection = state.select(node, position, params);
            state.show(node, &selection, position, report);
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
                let selection = element_states[i].select(node, eval_at, params);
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
                }
            }
            if !silent {
                mix_layer(out, bus, gain, layer.target, smoothing);
            }
        }
    }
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
    fn build(
        element: &Element,
        clips: &mut Vec<ClipNode>,
        params: &mut Vec<(u32, f32)>,
        resolve: &mut dyn FnMut(&str) -> (u32, f32),
    ) -> Self {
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
        let rule_params = element
            .conditional()
            .iter()
            .flat_map(|c| c.rules.iter())
            .map(|rule| match &rule.predicate {
                CompiledPredicate::ExternalParamCmp { key, .. } => {
                    let (id, value) = resolve(key);
                    params.iter().position(|p| p.0 == id).unwrap_or_else(|| {
                        params.push((id, value));
                        params.len() - 1
                    })
                }
                _ => NO_PARAM,
            })
            .collect();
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
        let Some(data) = &self.data else {
            return;
        };
        let left = &data.output_channel(0)[src..src + n];
        let right = &data.output_channel(1)[src..src + n];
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
    /// The activity last reported for the element.
    shown: ElementActivity,
    /// Seed of the element's random choices (Random elements, RandomChance rules). Each
    /// choice is a hash of this, the pass number and what is being chosen, so it holds for a
    /// whole pass. Changes on every reset, so no two plays make the same choices.
    rng: u32,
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
            shown: ElementActivity { pass: 0, clips: 0 },
            rng: seed,
        }
    }

    fn reset(&mut self) {
        *self = Self::new(mix(self.rng, 0x5EED, 0));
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
                // Pick among the other clips, so the one that just played never repeats.
                let step = 1 + mix(self.rng, self.loop_count, 0) as usize % (n - 1);
                self.current_index = (self.current_index + step) % n;
            }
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

    fn select(&mut self, node: &ElementNode, playhead: u64, params: &[(u32, f32)]) -> Selection {
        let n = node.clips.len;
        if n == 0 || !self.update_pass(node, playhead) {
            return Selection::Silent;
        }
        match node.kind {
            ElementType::Crossfade if n >= 2 => Selection::Crossfade,
            ElementType::Conditional => Selection::Clips(
                self.evaluate_conditional(node, playhead, params)
                    .unwrap_or_else(|| ActiveMix::single(0)),
            ),
            _ => Selection::Clips(ActiveMix::single(self.current_index.min(n - 1))),
        }
    }

    /// Clips chosen by the element's conditional rules, or None if nothing applies.
    fn evaluate_conditional(
        &self,
        node: &ElementNode,
        playhead: u64,
        params: &[(u32, f32)],
    ) -> Option<ActiveMix> {
        let cc = node.conditional.as_ref()?;
        let matches = |index: usize| {
            // 24 random bits make a uniform draw in [0, 1) that f32 holds exactly.
            let chance = (mix(self.rng, self.loop_count, index as u32 + 1) >> 8) as f32
                / (1u32 << 24) as f32;
            let param = node
                .rule_params
                .get(index)
                .and_then(|&slot| params.get(slot))
                .map_or(0.0, |p| p.1);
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
        ElementNode::build(&element, &mut Vec::new(), &mut Vec::new(), &mut |_| {
            (0, 0.0)
        })
    }

    /// Clip index chosen on each of `passes` passes through the element.
    fn choices(node: &ElementNode, passes: usize) -> Vec<usize> {
        let mut state = ElementState::new(1);
        (0..passes)
            .map(|_| {
                let pick = match state.select(node, 0, &[]) {
                    Selection::Clips(mix) => mix.entries[0].0,
                    _ => panic!("expected a single clip"),
                };
                state.select(node, 5000, &[]); // leave the element: the next entry is a new pass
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
        let mut state = ElementState::new(1);
        for pos in [0, 100, 500, 999] {
            state.select(&n, pos, &[]);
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
        let mut state = ElementState::new(1);
        let pick = |state: &mut ElementState, pos| match state.select(&n, pos, &[]) {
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
        let mut state = ElementState::new(1);
        let Selection::Clips(mix) = state.select(&n, 0, &[]) else {
            panic!()
        };
        assert_eq!(mix.len, MAX_ACTIVE_CLIPS, "capped at the active-clip limit");
        let total: f32 = mix.entries.iter().map(|e| e.1).sum();
        assert!((total - 1.0).abs() < 1e-6);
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
                let pick = |state: &mut ElementState, pos| match state.select(&n, pos, &[]) {
                    Selection::Clips(mix) => mix.entries[0].0,
                    _ => panic!("expected a single clip"),
                };
                let first = pick(&mut state, 0);
                for pos in [10, 500, 999] {
                    assert_eq!(pick(&mut state, pos), first, "a draw holds for the pass");
                }
                state.select(&n, 5000, &[]);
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
                    let Selection::Clips(mix) = state.select(&n, 0, &[]) else {
                        panic!()
                    };
                    state.select(&n, 5000, &[]);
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
            "rules": [{"target_clip": 1, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Ge", "value": 0.5}}]
        })));
        let mut params = Vec::new();
        let n = ElementNode::build(&element, &mut Vec::new(), &mut params, &mut |key| {
            assert_eq!(key, "tension");
            (42, 0.0)
        });
        assert_eq!(params, [(42, 0.0)]);
        let mut state = ElementState::new(1);
        let mut pick = |params: &[(u32, f32)]| match state.select(&n, 0, params) {
            Selection::Clips(mix) => mix.entries[0].0,
            _ => panic!(),
        };
        assert_eq!(pick(&params), 0);
        assert_eq!(pick(&[(42, 0.5)]), 1);
        assert_eq!(pick(&[(42, 0.49)]), 0);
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
        let n = ElementNode::build(&element, &mut Vec::new(), &mut params, &mut |_| (0, 0.0));
        let mut state = ElementState::new(1);
        let mut pick = |playhead, tension: f32| match state.select(&n, playhead, &[(0, tension)]) {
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

        // A mix holds at most `MAX_ACTIVE_CLIPS`; with nothing holding, the fallback plays.
        let always: Vec<_> = (0..6)
            .map(|i| json!({"target_clip": i % 3, "predicate": {"kind": "Always"}}))
            .collect();
        let mix = crate::element::CompiledConditional::from_params(
            &json!({"strategy": "AllPass", "rules": always}),
        );
        let (standings, fallback) = mix.standings(|_| 0.0, 3);
        assert_eq!(
            standings,
            [
                R::Plays,
                R::Plays,
                R::Plays,
                R::Plays,
                R::Outranked,
                R::Outranked
            ]
        );
        assert_eq!(fallback, F::Unused);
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
}
