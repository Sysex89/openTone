use crate::asset_manager::{AssetId, SharedClipData};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use serde_json::Value;
use std::cell::Cell;
use std::sync::Arc;

/// Element types that define how clips within an element behave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementType {
    /// Plays clips in order every time the element loops
    Sequential,
    /// Plays clips in round robin order every time the element loops
    RoundRobin,
    /// Randomly selects clips for playback
    Random,
    /// Plays clips based on game state/parameters
    Conditional,
    /// Smoothly transitions between clips based on a modulating waveform
    Crossfade,
}

impl ElementType {
    /// Returns a human-readable name for the element type
    pub fn name(&self) -> &'static str {
        match self {
            ElementType::Sequential => "Sequential",
            ElementType::RoundRobin => "Round Robin",
            ElementType::Random => "Random",
            ElementType::Conditional => "Conditional",
            ElementType::Crossfade => "Crossfade",
        }
    }

    /// Returns a short abbreviation for UI display
    pub fn abbreviation(&self) -> &'static str {
        match self {
            ElementType::Sequential => "SEQ",
            ElementType::RoundRobin => "RR",
            ElementType::Random => "RND",
            ElementType::Conditional => "COND",
            ElementType::Crossfade => "XFADE",
        }
    }

    /// Returns all available element types
    pub fn all() -> &'static [ElementType] {
        &[
            ElementType::Sequential,
            ElementType::RoundRobin,
            ElementType::Random,
            ElementType::Conditional,
            ElementType::Crossfade,
        ]
    }
}

/// Maximum number of source channels a clip may have. Bounded so the audio thread can
/// build its per-block input slice table on the stack instead of allocating.
pub const MAX_CLIP_CHANNELS: usize = 8;

/// Number of output channels clips are rendered into (the engine mixes in stereo).
pub const MIX_CHANNELS: usize = 2;

/// Input chunk size handed to the resampler per call.
const RESAMPLER_CHUNK_FRAMES: usize = 1024;

/// A sound clip within an element, holding the sound data and its resampler.
///
/// Construct with [`SoundClip::new`] off the audio thread: building the sinc resampler and
/// its buffers allocates, so the engine expects to receive fully built clips.
pub struct SoundClip {
    pub id: u64,
    pub element_id: u64,
    pub asset_id: AssetId,
    pub shared_data: Arc<SharedClipData>,
    /// Position of clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    /// Linear gain applied to this clip.
    pub gain: f32,
    /// Sample rate the resampler converts to (the engine/cue rate).
    pub target_sample_rate: u32,
    /// Each clip has its own resampler to convert its audio to the engine's sample rate.
    pub resampler: SincFixedIn<f32>,
    /// Resampled audio (always `MIX_CHANNELS` channels) that hasn't been sent to the output yet.
    /// Capacity is reserved up front so refilling it never allocates.
    pub resampled_buffer: Vec<Vec<f32>>,
    /// Scratch output for the resampler (one channel per source channel), preallocated.
    pub scratch: Vec<Vec<f32>>,
    /// Zero-padded input for the final partial chunk / flush (one chunk per source channel).
    pub pad: Vec<Vec<f32>>,
    /// Keep track of how many input frames have been consumed by the resampler.
    pub input_frames_consumed: usize,
    /// Keep track of how many frames from the `resampled_buffer` have been played.
    pub output_frames_consumed: usize,
    /// True once the resampler has been flushed after the last input frame.
    pub flushed: bool,
}

impl SoundClip {
    /// Build a clip that plays `shared_data` resampled to `target_sample_rate`.
    pub fn new(
        id: u64,
        element_id: u64,
        asset_id: AssetId,
        shared_data: Arc<SharedClipData>,
        element_offset_samples: u64,
        target_sample_rate: u32,
    ) -> Result<Self, String> {
        let source_rate = shared_data.source.get_format().sample_rate;
        let channels = shared_data.resampler_input.len();
        if channels == 0 || channels > MAX_CLIP_CHANNELS {
            return Err(format!(
                "unsupported channel count {channels} (1..={MAX_CLIP_CHANNELS})"
            ));
        }
        if source_rate == 0 || target_sample_rate == 0 {
            return Err("sample rate must be non-zero".to_string());
        }
        let resampler = SincFixedIn::<f32>::new(
            target_sample_rate as f64 / source_rate as f64,
            2.0,
            SincInterpolationParameters {
                sinc_len: 256,
                f_cutoff: 0.95,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 256,
                window: WindowFunction::BlackmanHarris2,
            },
            RESAMPLER_CHUNK_FRAMES,
            channels,
        )
        .map_err(|e| e.to_string())?;
        let max_out = resampler.output_frames_max();
        Ok(Self {
            id,
            element_id,
            asset_id,
            shared_data,
            element_offset_samples,
            gain: 1.0,
            target_sample_rate,
            resampler,
            // Built per channel: cloning a Vec (as `vec![v; n]` does) does not keep its capacity.
            resampled_buffer: (0..MIX_CHANNELS)
                .map(|_| Vec::with_capacity(max_out))
                .collect(),
            scratch: vec![vec![0.0; max_out]; channels],
            pad: vec![vec![0.0; RESAMPLER_CHUNK_FRAMES]; channels],
            input_frames_consumed: 0,
            output_frames_consumed: 0,
            flushed: false,
        }
        .rewound())
    }

    fn rewound(mut self) -> Self {
        self.rewind();
        self
    }

    /// Return to the start of the clip with a clean resampler state.
    pub fn rewind(&mut self) {
        self.input_frames_consumed = 0;
        self.output_frames_consumed = 0;
        self.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
        // SincFixedIn withholds its lookahead instead of delaying the output, so output
        // frame 0 is input frame 0 and no delay compensation is needed after a reset.
        self.resampler.reset();
        self.flushed = false;
    }

    /// Number of source frames in the clip.
    pub fn input_len(&self) -> usize {
        self.shared_data
            .resampler_input
            .first()
            .map_or(0, |ch| ch.len())
    }

    /// Length of the clip on the output timeline, in samples at `target_sample_rate`.
    pub fn output_len(&self) -> u64 {
        let source_rate = self.shared_data.source.get_format().sample_rate.max(1) as f64;
        (self.input_len() as f64 * self.target_sample_rate as f64 / source_rate).ceil() as u64
    }

    /// Drop any buffered output and position the resampler input for an absolute timeline position.
    pub fn retime(&mut self, position: u64, clip_absolute_start: u64) {
        self.rewind();
        self.input_frames_consumed = if position < clip_absolute_start {
            0
        } else {
            let source_rate = self.shared_data.source.get_format().sample_rate as f64;
            let ratio = self.target_sample_rate as f64 / source_rate;
            let within_output = position - clip_absolute_start;
            let within_input = (within_output as f64 / ratio).round() as usize;
            self.input_len().min(within_input)
        };
    }

    /// True once every source frame has been resampled and every buffered frame played.
    pub fn is_finished(&self) -> bool {
        self.input_frames_consumed >= self.input_len()
            && self.flushed
            && self.buffered_frames() == 0
    }

    fn buffered_frames(&self) -> usize {
        self.resampled_buffer[0].len() - self.output_frames_consumed
    }

    /// Mix up to `frames` frames of this clip into the interleaved stereo buffer `out`,
    /// scaled by `gains` (per output channel). Returns the sum of squares of what was written.
    /// Does not allocate.
    pub fn render_into(
        &mut self,
        out: &mut [f32],
        frames: usize,
        gains: [f32; MIX_CHANNELS],
    ) -> f32 {
        let mut sum_sq = 0.0f32;
        let mut written = 0usize;
        let gains = [gains[0] * self.gain, gains[1] * self.gain];
        while written < frames {
            // 1. Drain previously resampled output.
            let available = self.buffered_frames();
            if available > 0 {
                let n = available.min(frames - written);
                for i in 0..n {
                    for ch in 0..MIX_CHANNELS {
                        let s =
                            self.resampled_buffer[ch][self.output_frames_consumed + i] * gains[ch];
                        out[(written + i) * MIX_CHANNELS + ch] += s;
                        sum_sq += s * s;
                    }
                }
                written += n;
                self.output_frames_consumed += n;
                if self.output_frames_consumed == self.resampled_buffer[0].len() {
                    self.resampled_buffer.iter_mut().for_each(|c| c.clear());
                    self.output_frames_consumed = 0;
                }
                continue;
            }

            // 2. Resample the next chunk of input into the (now fully drained) buffer.
            self.resampled_buffer.iter_mut().for_each(|c| c.clear());
            self.output_frames_consumed = 0;
            let channels = self.shared_data.resampler_input.len();
            let start = self.input_frames_consumed;
            let remaining = self.input_len().saturating_sub(start);
            let needed = self.resampler.input_frames_next();
            let result = if remaining >= needed {
                let mut slices: [&[f32]; MAX_CLIP_CHANNELS] = [&[]; MAX_CLIP_CHANNELS];
                for (slot, ch) in slices
                    .iter_mut()
                    .zip(self.shared_data.resampler_input.iter())
                {
                    *slot = &ch[start..];
                }
                self.resampler
                    .process_into_buffer(&slices[..channels], &mut self.scratch, None)
            } else if remaining > 0 || !self.flushed {
                // Final short chunk, then one chunk of silence to push out the filter's
                // delayed tail. Pad into a preallocated buffer (rubato's helper allocates).
                if remaining == 0 {
                    self.flushed = true;
                }
                for (pad, src) in self
                    .pad
                    .iter_mut()
                    .zip(self.shared_data.resampler_input.iter())
                {
                    pad[..remaining].copy_from_slice(&src[start..start + remaining]);
                    pad[remaining..needed].fill(0.0);
                }
                let mut slices: [&[f32]; MAX_CLIP_CHANNELS] = [&[]; MAX_CLIP_CHANNELS];
                for (slot, pad) in slices.iter_mut().zip(self.pad.iter()) {
                    *slot = &pad[..needed];
                }
                self.resampler
                    .process_into_buffer(&slices[..channels], &mut self.scratch, None)
            } else {
                break;
            };
            let produced = match result {
                Ok((_, produced)) => produced,
                Err(_) => {
                    // Never panic on the audio thread; treat the clip as finished.
                    self.input_frames_consumed = self.input_len();
                    self.flushed = true;
                    break;
                }
            };
            self.input_frames_consumed =
                (start + needed.min(remaining.max(1))).min(self.input_len());
            if produced == 0 {
                continue;
            }
            for ch in 0..MIX_CHANNELS {
                let src = ch.min(channels - 1);
                self.resampled_buffer[ch].extend_from_slice(&self.scratch[src][..produced]);
            }
        }
        sum_sq
    }
}

/// Represents an element containing clips with interactive behaviors.
pub struct Element {
    pub id: u64,
    pub layer_id: u64,
    pub element_type: ElementType,
    pub name: String,
    pub clips: Vec<SoundClip>,
    // Timeline positioning
    pub start_time_samples: u64,
    pub duration_samples: u64,
    // State for element playback behavior
    pub current_index: usize, // For sequential/round-robin
    pub last_playhead: u64,   // Last playhead position the element was evaluated at
    /// Number of times the element has been re-entered (passes) since the last reset.
    pub loop_count: u32,
    /// True while the playhead is inside the element during the current pass.
    pub pass_active: bool,
    /// True once the element has been played since the last reset.
    pub has_played: bool,
    pub clip_weights: Vec<f32>, // Reusable buffer for weighted (crossfade) behaviors
    pub last_random_index: Option<usize>, // Avoid immediate repeats for Random
    // Fixed-size active mix set used by engine mixing loop (indices into clips + weight)
    pub active_mix: [(u16, f32); 4],
    pub active_mix_len: u8,
    pub compiled_conditional: Option<CompiledConditional>,
    /// Behavior parameters in export/runtime JSON form (e.g. conditional rules, crossfade
    /// curve). Kept verbatim so editors can round-trip them; see `set_behavior_params`.
    pub behavior_params: Option<Value>,
}

impl Element {
    /// Creates a new element with the specified parameters
    pub fn new(
        id: u64,
        layer_id: u64,
        element_type: ElementType,
        name: String,
        start_time_samples: u64,
        duration_samples: u64,
    ) -> Self {
        Self {
            id,
            layer_id,
            element_type,
            name,
            clips: Vec::new(),
            start_time_samples,
            duration_samples,
            current_index: 0,
            last_playhead: 0,
            loop_count: 0,
            pass_active: false,
            has_played: false,
            clip_weights: Vec::new(),
            last_random_index: None,
            active_mix: [(0, 0.0); 4],
            active_mix_len: 0,
            compiled_conditional: None,
            behavior_params: None,
        }
    }

    /// Set behavior parameters (export JSON form). Conditional rules are compiled immediately;
    /// call this off the audio thread.
    pub fn set_behavior_params(&mut self, params: Option<Value>) {
        self.compiled_conditional = None;
        if let Some(p) = params.as_ref()
            && p.get("rules").is_some()
        {
            self.compile_conditional_from_params(p);
        }
        self.behavior_params = params;
    }

    /// Copy of this element's structure and behavior parameters, without clips.
    pub fn duplicate_without_clips(&self, id: u64, name: String) -> Self {
        let mut copy = Element::new(
            id,
            self.layer_id,
            self.element_type,
            name,
            self.start_time_samples,
            self.duration_samples,
        );
        copy.compiled_conditional = self.compiled_conditional.clone();
        copy.behavior_params = self.behavior_params.clone();
        copy
    }

    /// Reset the element's playback state
    pub fn reset(&mut self) {
        self.current_index = 0;
        self.last_playhead = 0;
        self.loop_count = 0;
        self.pass_active = false;
        self.has_played = false;
        self.last_random_index = None;

        for clip in &mut self.clips {
            clip.rewind();
        }
    }

    /// True if `playhead` falls inside the element's time span.
    pub fn contains(&self, playhead: u64) -> bool {
        playhead >= self.start_time_samples
            && playhead < self.start_time_samples + self.duration_samples
    }

    /// Update pass state for a seek. Landing inside the element counts as being in (and having
    /// played) the current pass, so the clip choice does not change; landing outside means the
    /// next entry starts a new pass.
    pub fn reset_to_position(&mut self, position: u64) {
        self.last_playhead = position;
        if self.contains(position) {
            self.pass_active = true;
            self.has_played = true;
        } else {
            self.pass_active = false;
        }
    }

    /// Mark a pass boundary (e.g. the cue loop wrapped). The next time the element is evaluated
    /// inside its bounds it starts a new pass and advances its clip selection.
    pub fn begin_new_pass(&mut self) {
        self.pass_active = false;
    }

    /// Track entering/leaving the element. Returns whether `playhead` is inside the element.
    fn update_pass(&mut self, playhead: u64) -> bool {
        if !self.contains(playhead) {
            self.pass_active = false;
            return false;
        }
        if !self.pass_active {
            self.pass_active = true;
            if self.has_played {
                self.loop_count = self.loop_count.wrapping_add(1);
                self.on_loop();
            }
            self.has_played = true;
        }
        self.last_playhead = playhead;
        true
    }

    /// Select which clip index (if any) is active for behaviors that yield a single clip.
    /// For multi-clip (weighted) behaviors like Crossfade this returns None and the
    /// caller should invoke `update_crossfade_weights` to populate `clip_weights`.
    pub fn select_active_clip_index(&mut self, playhead: u64) -> Option<usize> {
        if self.clips.is_empty() {
            return None;
        }

        if self.update_pass(playhead) {
            match self.element_type {
                ElementType::Sequential | ElementType::RoundRobin | ElementType::Random => {
                    Some(self.current_index.min(self.clips.len() - 1))
                }
                ElementType::Conditional => Some(0), // placeholder
                ElementType::Crossfade => {
                    if self.duration_samples == 0 || self.clips.len() < 2 {
                        // Degenerate: behave like single clip
                        Some(0)
                    } else {
                        None // indicate multi-clip mix required
                    }
                }
            }
        } else {
            None
        }
    }

    /// Compute weights for crossfade behavior at a given playhead position.
    /// Returns true if weights were updated (multi-clip case) or false if
    /// behavior falls back to single-clip (no change / not crossfade).
    pub fn update_crossfade_weights(&mut self, playhead: u64) -> bool {
        if !matches!(self.element_type, ElementType::Crossfade) {
            return false;
        }
        if self.duration_samples == 0 || self.clips.len() < 2 {
            return false;
        }
        let element_pos = (playhead.saturating_sub(self.start_time_samples)) as f64;
        let dur = self.duration_samples as f64;
        if dur <= 0.0 {
            return false;
        }
        let mut phase = (element_pos / dur) % 1.0;
        if phase.is_sign_negative() {
            phase = 0.0;
        }
        let n = self.clips.len();
        self.ensure_weights();
        self.clip_weights.fill(0.0);
        let seg = phase * n as f64;
        let i0 = seg.floor() as usize % n;
        let t = (seg - seg.floor()) as f32;
        let i1 = (i0 + 1) % n;
        self.clip_weights[i0] = 1.0 - t;
        self.clip_weights[i1] = t;
        true
    }

    /// Called when the element starts a new pass to advance to the next clip
    fn on_loop(&mut self) {
        if self.clips.is_empty() {
            return;
        }
        match self.element_type {
            ElementType::Sequential => {
                // advance until end then hold last
                if self.current_index + 1 < self.clips.len() {
                    self.current_index += 1;
                }
            }
            ElementType::RoundRobin => {
                self.current_index = (self.current_index + 1) % self.clips.len();
            }
            ElementType::Random => {
                if self.clips.len() == 1 {
                    self.current_index = 0;
                    return;
                }
                // simple hash-based pseudo-random
                let base = (self.loop_count as usize).wrapping_mul(1103515245)
                    ^ (self.id as usize * 12345);
                let mut candidate = base % self.clips.len();
                if let Some(last) = self.last_random_index
                    && candidate == last
                {
                    candidate = (candidate + 1) % self.clips.len();
                }
                self.current_index = candidate;
                self.last_random_index = Some(candidate);
            }
            _ => {}
        }
    }

    /// Public helper primarily for tests to simulate a loop boundary.
    /// Not intended for real-time engine use outside controlled scenarios.
    pub fn advance_loop_for_test(&mut self) {
        self.on_loop();
    }

    /// Recompute clip resampler consumption for a new absolute playhead position (similar to Seek logic).
    pub fn retime_clips_for_playhead(&mut self, position: u64, cue_sample_rate: u32) {
        let _ = cue_sample_rate; // clips carry their own target rate
        self.last_playhead = position;
        for clip in self.clips.iter_mut() {
            let clip_absolute_start = self.start_time_samples + clip.element_offset_samples;
            clip.retime(position, clip_absolute_start);
        }
    }

    /// Compile conditional params JSON (export format) into fast runtime structure.
    pub fn compile_conditional_from_params(&mut self, params: &Value) {
        // Expect keys: strategy, default_clip, rules: [ { target_clip, predicate:{kind,...}, weight?, priority? } ]
        let strategy_str = params
            .get("strategy")
            .and_then(|v| v.as_str())
            .unwrap_or("FirstMatch");
        let strategy = match strategy_str {
            "Weighted" => ConditionalStrategy::Weighted,
            "AllPass" => ConditionalStrategy::AllPass,
            _ => ConditionalStrategy::FirstMatch,
        };
        let default_clip = params
            .get("default_clip")
            .and_then(|v| v.as_u64())
            .map(|v| v as u32);
        let mut compiled_rules = Vec::new();
        if let Some(rules) = params.get("rules").and_then(|v| v.as_array()) {
            for r in rules {
                let target_clip = r.get("target_clip").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let weight = r
                    .get("weight")
                    .and_then(|v| v.as_f64())
                    .map(|f| f as f32)
                    .unwrap_or(1.0);
                let priority = r
                    .get("priority")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u8)
                    .unwrap_or(0);
                let pred_val = r.get("predicate").unwrap_or(&Value::Null);
                let predicate = CompiledPredicate::from_json(pred_val);
                compiled_rules.push(CompiledRule {
                    target_clip,
                    weight,
                    priority,
                    predicate,
                });
            }
        }
        // Basic sort for FirstMatch by priority ascending
        if matches!(strategy, ConditionalStrategy::FirstMatch) {
            compiled_rules.sort_by_key(|r| r.priority);
        }
        self.compiled_conditional = Some(CompiledConditional {
            strategy,
            default_clip,
            rules: compiled_rules,
        });
    }

    /// Evaluate conditional behavior if compiled. Populates active_mix. Returns true if applied.
    pub fn evaluate_conditional(&mut self, playhead: u64) -> bool {
        let Some(cc) = &self.compiled_conditional else {
            return false;
        };
        if self.clips.is_empty() {
            return false;
        }
        self.active_mix_len = 0;
        match cc.strategy {
            ConditionalStrategy::FirstMatch => {
                for rule in &cc.rules {
                    if rule.predicate.evaluate(playhead, self.loop_count)
                        && (rule.target_clip as usize) < self.clips.len()
                    {
                        self.active_mix[0] = (rule.target_clip as u16, 1.0);
                        self.active_mix_len = 1;
                        return true;
                    }
                }
                if let Some(dc) = cc.default_clip
                    && (dc as usize) < self.clips.len()
                {
                    self.active_mix[0] = (dc as u16, 1.0);
                    self.active_mix_len = 1;
                    return true;
                }
            }
            ConditionalStrategy::Weighted | ConditionalStrategy::AllPass => {
                let mut total = 0.0f32;
                for (i, rule) in cc.rules.iter().enumerate() {
                    if i >= self.active_mix.len() {
                        break;
                    }
                    if rule.predicate.evaluate(playhead, self.loop_count)
                        && (rule.target_clip as usize) < self.clips.len()
                    {
                        let w = if matches!(cc.strategy, ConditionalStrategy::AllPass) {
                            1.0
                        } else {
                            rule.weight.max(0.0)
                        };
                        self.active_mix[self.active_mix_len as usize] =
                            (rule.target_clip as u16, w);
                        self.active_mix_len += 1;
                        total += w;
                    }
                }
                if self.active_mix_len == 0 {
                    if let Some(dc) = cc.default_clip
                        && (dc as usize) < self.clips.len()
                    {
                        self.active_mix[0] = (dc as u16, 1.0);
                        self.active_mix_len = 1;
                        return true;
                    }
                } else if total > 0.0 {
                    for i in 0..self.active_mix_len as usize {
                        let (_, ref mut w) = self.active_mix[i];
                        *w /= total;
                    }
                    return true;
                }
            }
        }
        self.active_mix_len > 0
    }

    /// Prepares the active mix set for the current playhead. Returns number of active entries.
    pub fn prepare_mix_set(&mut self, playhead: u64) -> u8 {
        self.active_mix_len = 0;
        if self.clips.is_empty() {
            return 0;
        }
        if !self.update_pass(playhead) {
            return 0;
        }

        match self.element_type {
            ElementType::Crossfade => {
                if self.duration_samples == 0 || self.clips.len() < 2 {
                    // Single clip fallback
                    let idx = self.current_index.min(self.clips.len() - 1) as u16;
                    self.active_mix[0] = (idx, 1.0);
                    self.active_mix_len = 1;
                } else {
                    let element_pos = (playhead.saturating_sub(self.start_time_samples)) as f64;
                    let dur = self.duration_samples as f64;
                    if dur <= 0.0 {
                        return 0;
                    }
                    let mut phase = (element_pos / dur) % 1.0;
                    if phase.is_sign_negative() {
                        phase = 0.0;
                    }
                    let n = self.clips.len();
                    let seg = phase * n as f64;
                    let i0 = seg.floor() as usize % n;
                    let t = (seg - seg.floor()) as f32;
                    let i1 = (i0 + 1) % n;
                    self.active_mix[0] = (i0 as u16, 1.0 - t);
                    self.active_mix[1] = (i1 as u16, t);
                    self.active_mix_len = 2;
                }
            }
            ElementType::Conditional => {
                if !self.evaluate_conditional(playhead) {
                    // fallback silent or first clip if exists
                    if !self.clips.is_empty() {
                        self.active_mix[0] = (0, 1.0);
                        self.active_mix_len = 1;
                    }
                }
            }
            _ => {
                // Single-clip behaviors
                let idx = self.current_index.min(self.clips.len() - 1) as u16;
                self.active_mix[0] = (idx, 1.0);
                self.active_mix_len = 1;
            }
        }
        self.active_mix_len
    }

    fn ensure_weights(&mut self) {
        if self.clip_weights.len() != self.clips.len() {
            self.clip_weights.resize(self.clips.len(), 0.0);
        }
    }

    /// Add a clip to this element
    pub fn add_clip(&mut self, clip: SoundClip) {
        self.clips.push(clip);
    }

    /// Remove a clip by ID
    pub fn remove_clip(&mut self, clip_id: u64) {
        self.clips.retain(|c| c.id != clip_id);
    }

    /// Find a clip by ID
    pub fn find_clip_mut(&mut self, clip_id: u64) -> Option<&mut SoundClip> {
        self.clips.iter_mut().find(|c| c.id == clip_id)
    }
}

/// Information about a clip, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub id: u64,
    pub element_id: u64,
    pub asset_id: String,
    pub name: String,
    /// Start position of the clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    /// Length on the engine timeline (samples at the engine rate)
    pub length_samples: u64,
    /// Clip gain in decibels
    pub gain_db: f32,
}

/// Information about an element, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct ElementInfo {
    pub id: u64,
    pub layer_id: u64,
    pub element_type: ElementType,
    pub name: String,
    pub clips: Vec<ClipInfo>,
    /// Start position of the element on the timeline in samples
    pub start_time_samples: u64,
    /// Duration of the element in samples (0 = auto-size based on clips)
    pub duration_samples: u64,
    /// Behavior parameters in export JSON form (see `Element::behavior_params`)
    pub behavior_params: Option<Value>,
}

impl From<&SoundClip> for ClipInfo {
    fn from(clip: &SoundClip) -> Self {
        Self {
            id: clip.id,
            element_id: clip.element_id,
            asset_id: clip.asset_id.clone(),
            name: clip.shared_data.source.get_name().to_string(),
            element_offset_samples: clip.element_offset_samples,
            length_samples: clip.output_len(),
            gain_db: if clip.gain > 0.0 {
                20.0 * clip.gain.log10()
            } else {
                f32::NEG_INFINITY
            },
        }
    }
}

impl From<&Element> for ElementInfo {
    fn from(element: &Element) -> Self {
        Self {
            id: element.id,
            layer_id: element.layer_id,
            element_type: element.element_type,
            name: element.name.clone(),
            clips: element.clips.iter().map(ClipInfo::from).collect(),
            start_time_samples: element.start_time_samples,
            duration_samples: element.duration_samples,
            behavior_params: element.behavior_params.clone(),
        }
    }
}

// ------- Conditional runtime compilation structures -------

#[derive(Debug, Clone, Copy)]
pub enum ConditionalStrategy {
    FirstMatch,
    Weighted,
    AllPass,
}

#[derive(Debug, Clone)]
pub struct CompiledConditional {
    pub strategy: ConditionalStrategy,
    pub default_clip: Option<u32>,
    pub rules: Vec<CompiledRule>,
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub target_clip: u32,
    pub weight: f32,
    pub priority: u8,
    pub predicate: CompiledPredicate,
}

#[derive(Debug, Clone)]
pub enum CompiledPredicate {
    Always,
    PlayheadRange { start: u64, end: u64 },
    LoopCountModulo { modulo: u32, equals: u32 },
    RandomChance { probability: f32, state: Cell<u32> },
    ExternalParamCmp { key: String, op: CmpOp, value: f32 }, // placeholder (no param store yet)
}

#[derive(Debug, Clone, Copy)]
pub enum CmpOp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Ne,
}

impl CompiledPredicate {
    pub fn from_json(v: &serde_json::Value) -> Self {
        let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("Always");
        match kind {
            "PlayheadRange" => Self::PlayheadRange {
                start: v.get("start").and_then(|x| x.as_u64()).unwrap_or(0),
                end: v.get("end").and_then(|x| x.as_u64()).unwrap_or(0),
            },
            "LoopCountModulo" => Self::LoopCountModulo {
                modulo: v.get("modulo").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
                equals: v.get("equals").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            },
            "RandomChance" => {
                let p = v
                    .get("probability")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0) as f32;
                Self::RandomChance {
                    probability: p,
                    state: Cell::new(0x12345678),
                }
            }
            "ExternalParamCmp" => {
                let op_str = v.get("op").and_then(|x| x.as_str()).unwrap_or("Eq");
                let op = match op_str {
                    "Lt" => CmpOp::Lt,
                    "Le" => CmpOp::Le,
                    "Ge" => CmpOp::Ge,
                    "Gt" => CmpOp::Gt,
                    "Ne" => CmpOp::Ne,
                    _ => CmpOp::Eq,
                };
                Self::ExternalParamCmp {
                    key: v
                        .get("key")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    op,
                    value: v.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32,
                }
            }
            _ => Self::Always,
        }
    }

    pub fn evaluate(&self, playhead: u64, loop_count: u32) -> bool {
        match self {
            CompiledPredicate::Always => true,
            CompiledPredicate::PlayheadRange { start, end } => {
                playhead >= *start && playhead < *end
            }
            CompiledPredicate::LoopCountModulo { modulo, equals } => {
                if *modulo == 0 {
                    false
                } else {
                    loop_count % *modulo == *equals
                }
            }
            CompiledPredicate::RandomChance { probability, state } => {
                let mut s = state.get();
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                let val = s as f32 / u32::MAX as f32;
                state.set(s);
                val < *probability
            }
            CompiledPredicate::ExternalParamCmp { .. } => false, // not implemented yet
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::{SoundFormat, SoundSource};

    #[test]
    fn every_output_channel_is_preallocated() {
        // Refilling the output buffer happens on the audio thread, so every channel must
        // already have room for a full resampler chunk.
        let format = SoundFormat {
            sample_rate: 44_100,
            channels: 1,
            bits_per_sample: 16,
        };
        let source = SoundSource::new("t.wav".into(), format, true, "t.wav".into(), 10, vec![]);
        let shared = Arc::new(SharedClipData {
            source,
            resampler_input: vec![vec![0.0; 10]],
        });
        let clip = SoundClip::new(0, 0, "t.wav".into(), shared, 0, 48_000).unwrap();
        let max_out = clip.resampler.output_frames_max();
        assert_eq!(clip.resampled_buffer.len(), MIX_CHANNELS);
        for (ch, buf) in clip.resampled_buffer.iter().enumerate() {
            assert!(
                buf.capacity() >= max_out,
                "channel {ch} has capacity {} < {max_out}",
                buf.capacity()
            );
        }
    }
}
