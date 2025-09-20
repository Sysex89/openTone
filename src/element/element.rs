use std::sync::Arc;
use rubato::{Resampler, SincFixedIn};
use crate::asset_manager::{AssetId, SharedClipData};
use serde_json::Value;
use std::cell::Cell;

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

/// A sound clip within an element, holding the sound data and its resampler.
pub struct SoundClip {
    pub id: u64,
    pub element_id: u64,
    pub asset_id: AssetId,
    pub shared_data: Arc<SharedClipData>,
    /// Position of clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    /// Each clip has its own resampler to convert its audio to the engine's sample rate.
    pub resampler: SincFixedIn<f32>,
    /// A buffer to hold resampled audio that hasn't been sent to the output yet.
    pub resampled_buffer: Vec<Vec<f32>>,
    /// Keep track of how many input frames have been consumed by the resampler.
    pub input_frames_consumed: usize,
    /// Keep track of how many frames from the `resampled_buffer` have been played.
    pub output_frames_consumed: usize,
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
    pub last_playhead: u64,   // Track last playhead position to detect loops
    pub loop_count: u32,      // Track number of times element has looped
    pub clip_weights: Vec<f32>, // Reusable buffer for weighted (crossfade) behaviors
    pub last_random_index: Option<usize>, // Avoid immediate repeats for Random
    // Fixed-size active mix set used by engine mixing loop (indices into clips + weight)
    pub active_mix: [(u16, f32); 4],
    pub active_mix_len: u8,
    pub compiled_conditional: Option<CompiledConditional>,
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
            clip_weights: Vec::new(),
            last_random_index: None,
            active_mix: [(0,0.0); 4],
            active_mix_len: 0,
            compiled_conditional: None,
        }
    }

    /// Reset the element's playback state
    pub fn reset(&mut self) {
        self.current_index = 0;
        self.last_playhead = 0;
        self.loop_count = 0;
        self.last_random_index = None;
        
        for clip in &mut self.clips {
            clip.input_frames_consumed = 0;
            clip.output_frames_consumed = 0;
            clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
        }
    }

    /// Reset element state for a specific playhead position
    pub fn reset_to_position(&mut self, position: u64) {
        self.last_playhead = position;
        
        if position < self.start_time_samples {
            self.current_index = 0;
            self.loop_count = 0;
        } else if self.duration_samples > 0 {
            let position_in_element = position - self.start_time_samples;
            self.loop_count = (position_in_element / self.duration_samples) as u32;
        }
    }

    /// Select which clip index (if any) is active for behaviors that yield a single clip.
    /// For multi-clip (weighted) behaviors like Crossfade this returns None and the
    /// caller should invoke `update_crossfade_weights` to populate `clip_weights`.
    pub fn select_active_clip_index(&mut self, playhead: u64) -> Option<usize> {
        if self.clips.is_empty() {
            return None;
        }

        // Check if we're within the element's time bounds
        let element_end = self.start_time_samples + self.duration_samples;
        if playhead >= self.start_time_samples && playhead < element_end {
            // We're within the element's bounds
            
            // Check if we've crossed a loop boundary
            if self.duration_samples > 0 {
                let position_in_element = playhead - self.start_time_samples;
                let current_loop = (position_in_element / self.duration_samples) as u32;
                
                if current_loop > self.loop_count {
                    self.loop_count = current_loop;
                    self.on_loop();
                }
            }
            
            self.last_playhead = playhead;
            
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
        if !matches!(self.element_type, ElementType::Crossfade) { return false; }
        if self.duration_samples == 0 || self.clips.len() < 2 { return false; }
        let element_pos = (playhead.saturating_sub(self.start_time_samples)) as f64;
        let dur = self.duration_samples as f64;
        if dur <= 0.0 { return false; }
        let mut phase = (element_pos / dur) % 1.0;
        if phase.is_sign_negative() { phase = 0.0; }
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

    /// Called when the element loops to advance to the next clip
    fn on_loop(&mut self) {
        match self.element_type {
            ElementType::Sequential => {
                // advance until end then hold last
                if self.current_index + 1 < self.clips.len() { self.current_index += 1; }
            }
            ElementType::RoundRobin => {
                self.current_index = (self.current_index + 1) % self.clips.len();
            }
            ElementType::Random => {
                if self.clips.len() == 1 { self.current_index = 0; return; }
                // simple hash-based pseudo-random
                let base = (self.loop_count as usize).wrapping_mul(1103515245) ^ (self.id as usize * 12345);
                let mut candidate = base % self.clips.len();
                if let Some(last) = self.last_random_index { if candidate == last { candidate = (candidate + 1) % self.clips.len(); } }
                self.current_index = candidate;
                self.last_random_index = Some(candidate);
            }
            _ => {}
        }
    }

    /// Public helper primarily for tests to simulate a loop boundary.
    /// Not intended for real-time engine use outside controlled scenarios.
    pub fn advance_loop_for_test(&mut self) { self.on_loop(); }

    /// Recompute clip resampler consumption for a new absolute playhead position (similar to Seek logic).
    pub fn retime_clips_for_playhead(&mut self, position: u64, cue_sample_rate: u32) {
        self.last_playhead = position;
        for clip in self.clips.iter_mut() {
            clip.output_frames_consumed = 0;
            clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
            let source_rate = clip.shared_data.source.get_format().sample_rate;
            let ratio = cue_sample_rate as f64 / source_rate as f64;
            let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
            let clip_absolute_start = self.start_time_samples + clip.element_offset_samples;
            if position < clip_absolute_start { clip.input_frames_consumed = 0; }
            else {
                let position_within_clip_output = position - clip_absolute_start;
                let position_within_clip_input = (position_within_clip_output as f64 / ratio).round() as usize;
                clip.input_frames_consumed = clip_input_len.min(position_within_clip_input);
            }
        }
    }

    /// Compile conditional params JSON (export format) into fast runtime structure.
    pub fn compile_conditional_from_params(&mut self, params: &Value) {
        // Expect keys: strategy, default_clip, rules: [ { target_clip, predicate:{kind,...}, weight?, priority? } ]
        let strategy_str = params.get("strategy").and_then(|v| v.as_str()).unwrap_or("FirstMatch");
        let strategy = match strategy_str {
            "Weighted" => ConditionalStrategy::Weighted,
            "AllPass" => ConditionalStrategy::AllPass,
            _ => ConditionalStrategy::FirstMatch,
        };
        let default_clip = params.get("default_clip").and_then(|v| v.as_u64()).map(|v| v as u32);
        let mut compiled_rules = Vec::new();
        if let Some(rules) = params.get("rules").and_then(|v| v.as_array()) {
            for r in rules {
                let target_clip = r.get("target_clip").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let weight = r.get("weight").and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(1.0);
                let priority = r.get("priority").and_then(|v| v.as_u64()).map(|v| v as u8).unwrap_or(0);
                let pred_val = r.get("predicate").unwrap_or(&Value::Null);
                let predicate = CompiledPredicate::from_json(pred_val);
                compiled_rules.push(CompiledRule { target_clip, weight, priority, predicate });
            }
        }
        // Basic sort for FirstMatch by priority ascending
        if matches!(strategy, ConditionalStrategy::FirstMatch) {
            compiled_rules.sort_by_key(|r| r.priority);
        }
        self.compiled_conditional = Some(CompiledConditional { strategy, default_clip, rules: compiled_rules });
    }

    /// Evaluate conditional behavior if compiled. Populates active_mix. Returns true if applied.
    pub fn evaluate_conditional(&mut self, playhead: u64) -> bool {
        let Some(cc) = &self.compiled_conditional else { return false; };
        if self.clips.is_empty() { return false; }
        self.active_mix_len = 0;
        match cc.strategy {
            ConditionalStrategy::FirstMatch => {
                for rule in &cc.rules {
                    if rule.predicate.evaluate(playhead, self.loop_count) {
                        if (rule.target_clip as usize) < self.clips.len() {
                            self.active_mix[0] = (rule.target_clip as u16, 1.0);
                            self.active_mix_len = 1;
                            return true;
                        }
                    }
                }
                if let Some(dc) = cc.default_clip { if (dc as usize) < self.clips.len() { self.active_mix[0]=(dc as u16,1.0); self.active_mix_len=1; return true; } }
            }
            ConditionalStrategy::Weighted | ConditionalStrategy::AllPass => {
                let mut total = 0.0f32;
                for (i,rule) in cc.rules.iter().enumerate() { if i>= self.active_mix.len() { break; } if rule.predicate.evaluate(playhead, self.loop_count) { if (rule.target_clip as usize) < self.clips.len() { let w = if matches!(cc.strategy, ConditionalStrategy::AllPass) {1.0} else {rule.weight.max(0.0)}; self.active_mix[self.active_mix_len as usize] = (rule.target_clip as u16, w); self.active_mix_len +=1; total += w; } } }
                if self.active_mix_len==0 { if let Some(dc)=cc.default_clip { if (dc as usize) < self.clips.len() { self.active_mix[0]=(dc as u16,1.0); self.active_mix_len=1; return true; }} }
                else if total>0.0 { for i in 0..self.active_mix_len as usize { let (_,ref mut w)= self.active_mix[i]; *w /= total; } return true; }
            }
        }
        self.active_mix_len>0
    }

    /// Prepares the active mix set for the current playhead. Returns number of active entries.
    pub fn prepare_mix_set(&mut self, playhead: u64) -> u8 {
        self.active_mix_len = 0;
        if self.clips.is_empty() { return 0; }
        let element_end = self.start_time_samples + self.duration_samples;
        if !(playhead >= self.start_time_samples && playhead < element_end) { return 0; }

        // Loop detection (reuse logic from selection path)
        if self.duration_samples > 0 {
            let position_in_element = playhead - self.start_time_samples;
            let current_loop = (position_in_element / self.duration_samples) as u32;
            if current_loop > self.loop_count { self.loop_count = current_loop; self.on_loop(); }
        }
        self.last_playhead = playhead;

        match self.element_type {
            ElementType::Crossfade => {
                if self.duration_samples == 0 || self.clips.len() < 2 {
                    // Single clip fallback
                    let idx = self.current_index.min(self.clips.len()-1) as u16;
                    self.active_mix[0] = (idx, 1.0);
                    self.active_mix_len = 1;
                } else {
                    let element_pos = (playhead.saturating_sub(self.start_time_samples)) as f64;
                    let dur = self.duration_samples as f64;
                    if dur <= 0.0 { return 0; }
                    let mut phase = (element_pos / dur) % 1.0; if phase.is_sign_negative() { phase = 0.0; }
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
                    if !self.clips.is_empty() { self.active_mix[0]=(0,1.0); self.active_mix_len=1; }
                }
            }
            _ => {
                // Single-clip behaviors
                let idx = self.current_index.min(self.clips.len()-1) as u16;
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
    pub length_samples: u64,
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
}

impl From<&SoundClip> for ClipInfo {
    fn from(clip: &SoundClip) -> Self {
        use crate::sound::TimeUnit;
        Self {
            id: clip.id,
            element_id: clip.element_id,
            asset_id: clip.shared_data.source.get_path().to_string(),
            name: clip.shared_data.source.get_name().to_string(),
            element_offset_samples: clip.element_offset_samples,
            length_samples: clip.shared_data.source.get_length(TimeUnit::Samples),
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
        }
    }
}

// ------- Conditional runtime compilation structures -------

#[derive(Debug, Clone, Copy)]
pub enum ConditionalStrategy { FirstMatch, Weighted, AllPass }

#[derive(Debug, Clone)]
pub struct CompiledConditional { pub strategy: ConditionalStrategy, pub default_clip: Option<u32>, pub rules: Vec<CompiledRule> }

#[derive(Debug, Clone)]
pub struct CompiledRule { pub target_clip: u32, pub weight: f32, pub priority: u8, pub predicate: CompiledPredicate }

#[derive(Debug, Clone)]
pub enum CompiledPredicate {
    Always,
    PlayheadRange { start: u64, end: u64 },
    LoopCountModulo { modulo: u32, equals: u32 },
    RandomChance { probability: f32, state: Cell<u32> },
    ExternalParamCmp { key: String, op: CmpOp, value: f32 }, // placeholder (no param store yet)
}

#[derive(Debug, Clone, Copy)]
pub enum CmpOp { Lt, Le, Eq, Ge, Gt, Ne }

impl CompiledPredicate {
    pub fn from_json(v: &serde_json::Value) -> Self {
        let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("Always");
        match kind {
            "PlayheadRange" => Self::PlayheadRange { start: v.get("start").and_then(|x| x.as_u64()).unwrap_or(0), end: v.get("end").and_then(|x| x.as_u64()).unwrap_or(0) },
            "LoopCountModulo" => Self::LoopCountModulo { modulo: v.get("modulo").and_then(|x| x.as_u64()).unwrap_or(1) as u32, equals: v.get("equals").and_then(|x| x.as_u64()).unwrap_or(0) as u32 },
            "RandomChance" => {
                let p = v.get("probability").and_then(|x| x.as_f64()).unwrap_or(1.0).clamp(0.0, 1.0) as f32;
                Self::RandomChance { probability: p, state: Cell::new(0x12345678) }
            }
            "ExternalParamCmp" => {
                let op_str = v.get("op").and_then(|x| x.as_str()).unwrap_or("Eq");
                let op = match op_str { "Lt"=>CmpOp::Lt, "Le"=>CmpOp::Le, "Ge"=>CmpOp::Ge, "Gt"=>CmpOp::Gt, "Ne"=>CmpOp::Ne, _=>CmpOp::Eq };
                Self::ExternalParamCmp { key: v.get("key").and_then(|x| x.as_str()).unwrap_or("").to_string(), op, value: v.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32 }
            }
            _ => Self::Always,
        }
    }

    pub fn evaluate(&self, playhead: u64, loop_count: u32) -> bool {
        match self {
            CompiledPredicate::Always => true,
            CompiledPredicate::PlayheadRange { start, end } => playhead >= *start && playhead < *end,
            CompiledPredicate::LoopCountModulo { modulo, equals } => if *modulo == 0 { false } else { loop_count % *modulo == *equals },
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