use crate::assets::AudioData;
use serde_json::Value;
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

/// The shape of a crossfade: how a Crossfade element blends neighbouring clips, or how a
/// Conditional element moves between clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossfadeCurve {
    /// Gains sum to one (suits correlated material, e.g. takes of the same part).
    #[default]
    Linear,
    /// Powers sum to one (suits unrelated material: no dip in loudness mid-fade).
    EqualPower,
}

impl CrossfadeCurve {
    /// The curve named `name` (`"Linear"` or `"EqualPower"`), or `default`.
    pub fn from_name(name: Option<&str>, default: Self) -> Self {
        match name {
            Some("Linear") => Self::Linear,
            Some("EqualPower") => Self::EqualPower,
            _ => default,
        }
    }

    /// Gain of a sound fading in, `t` of the way through (0 to 1). The sound fading out
    /// meanwhile has the gain at `1 - t`.
    pub fn gain(self, t: f32) -> f32 {
        match self {
            Self::Linear => t,
            Self::EqualPower => (t * std::f32::consts::FRAC_PI_2).sin(),
        }
    }
}

/// A placement of audio inside an element. Cheap to clone: the audio itself is shared.
#[derive(Clone, Debug)]
pub struct Clip {
    pub id: u64,
    pub element_id: u64,
    /// Where the audio came from (its file path).
    pub asset_id: String,
    /// File name of the audio, for display.
    pub name: String,
    /// The audio, or `None` while the clip's bank is unloaded (the clip then plays silence
    /// but keeps its place and length).
    pub data: Option<Arc<AudioData>>,
    /// Position of the clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    /// Linear gain applied to this clip.
    pub gain: f32,
    /// Where in its audio file the clip starts, at the engine rate.
    source_offset_samples: u64,
    /// Length at the engine rate; kept while the audio is unloaded.
    length_samples: u64,
    /// Length of the whole audio file at the engine rate (as far as known while it is
    /// unloaded or missing).
    source_length_samples: u64,
    /// Fades at the clip's start and end, in samples; together never longer than the clip.
    fade_in_samples: u64,
    fade_out_samples: u64,
    pub fade_curve: CrossfadeCurve,
}

impl Clip {
    /// A clip playing `data` from `element_offset_samples` into its element. The engine
    /// assigns `id` and `element_id` when the clip is added.
    pub fn new(data: Arc<AudioData>, element_offset_samples: u64) -> Self {
        let frames = data.frames() as u64;
        Self {
            id: 0,
            element_id: 0,
            asset_id: data.path().to_string(),
            name: data.name().to_string(),
            data: Some(data),
            element_offset_samples,
            gain: 1.0,
            source_offset_samples: 0,
            length_samples: frames,
            source_length_samples: frames,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_curve: CrossfadeCurve::default(),
        }
    }

    /// A clip whose audio file could not be read: silent, keeping its place, length (at the
    /// engine rate) and file path until the file is found (see `EngineMessage::RelinkAudio`).
    pub fn missing(
        asset_id: impl Into<String>,
        name: impl Into<String>,
        element_offset_samples: u64,
        length_samples: u64,
    ) -> Self {
        Self {
            id: 0,
            element_id: 0,
            asset_id: asset_id.into(),
            name: name.into(),
            data: None,
            element_offset_samples,
            gain: 1.0,
            source_offset_samples: 0,
            length_samples,
            source_length_samples: length_samples,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_curve: CrossfadeCurve::default(),
        }
    }

    /// Length of the clip on the timeline, in samples at the engine rate.
    pub fn len_samples(&self) -> u64 {
        self.length_samples
    }

    /// Where in its audio file the clip starts, in samples at the engine rate.
    pub fn source_offset_samples(&self) -> u64 {
        self.source_offset_samples
    }

    /// Length of the clip's whole audio file, in samples at the engine rate.
    pub fn source_len_samples(&self) -> u64 {
        self.source_length_samples
    }

    pub fn fade_in_samples(&self) -> u64 {
        self.fade_in_samples
    }

    pub fn fade_out_samples(&self) -> u64 {
        self.fade_out_samples
    }

    /// Play `length` samples of the audio file from `source_offset`, both kept inside the
    /// file (and the clip at least one sample long). The fades shorten to fit. Without its
    /// audio the file's length is not known, so the trim is taken as it is until the audio
    /// arrives (see [`Clip::set_data`]).
    pub fn set_trim(&mut self, source_offset: u64, length: u64) {
        if self.data.is_none() {
            self.source_length_samples = self
                .source_length_samples
                .max(source_offset.saturating_add(length));
        }
        let file = self.source_length_samples.max(1);
        self.source_offset_samples = source_offset.min(file - 1);
        self.length_samples = length.clamp(1, file - self.source_offset_samples);
        self.set_fades(self.fade_in_samples, self.fade_out_samples);
    }

    /// Fade in over the clip's first `fade_in` samples and out over its last `fade_out`,
    /// shortened so that together they fit the clip.
    pub fn set_fades(&mut self, fade_in: u64, fade_out: u64) {
        self.fade_in_samples = fade_in.min(self.length_samples);
        self.fade_out_samples = fade_out.min(self.length_samples - self.fade_in_samples);
    }

    /// Give the clip its audio (back). The trim is kept as far as the audio reaches.
    pub fn set_data(&mut self, data: Arc<AudioData>) {
        self.source_length_samples = data.frames() as u64;
        self.data = Some(data);
        self.set_trim(self.source_offset_samples, self.length_samples);
    }

    /// Gain in decibels (negative infinity for a gain of zero).
    pub fn gain_db(&self) -> f32 {
        if self.gain > 0.0 {
            20.0 * self.gain.log10()
        } else {
            f32::NEG_INFINITY
        }
    }

    /// Set the gain in decibels.
    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.gain = if gain_db.is_finite() {
            10f32.powf(gain_db / 20.0)
        } else if gain_db > 0.0 {
            1.0
        } else {
            0.0
        };
    }
}

/// An element: a span of the timeline holding clips with an interactive behavior.
///
/// This is the editable model; playback state (which clip is next, how many passes have
/// played) lives with the audio thread's render graph.
#[derive(Clone, Debug)]
pub struct Element {
    pub id: u64,
    pub layer_id: u64,
    pub element_type: ElementType,
    pub name: String,
    pub clips: Vec<Clip>,
    pub start_time_samples: u64,
    pub duration_samples: u64,
    /// Behavior parameters in export/runtime JSON form (e.g. conditional rules, crossfade
    /// curve). Kept verbatim so editors can round-trip them; see `set_behavior_params`.
    pub behavior_params: Option<Value>,
    compiled_conditional: Option<CompiledConditional>,
    crossfade_curve: CrossfadeCurve,
    random: RandomSettings,
    /// Elements sharing a link ID share their contents (name, type, behavior, clips): an
    /// edit to one is copied to the others. Each keeps its own place and length.
    pub link: Option<u64>,
}

/// How a Random element chooses its clips.
#[derive(Debug, Clone, PartialEq)]
pub struct RandomSettings {
    /// Every clip plays once before any repeats.
    pub shuffle: bool,
    /// Not one of the last this many played (1 to 8; 1: never the same twice running).
    pub avoid_last: u8,
    /// Each clip's chance relative to the others, by clip index (missing: 1).
    pub weights: Vec<f32>,
    /// Whether what it played carries on across plays of its cue.
    pub remember: bool,
}

impl Default for RandomSettings {
    fn default() -> Self {
        Self {
            shuffle: false,
            avoid_last: 1,
            weights: Vec::new(),
            remember: false,
        }
    }
}

impl RandomSettings {
    /// The settings in behavior parameter JSON (see `opentone_format::behavior::random_params`).
    pub fn from_params(params: Option<&Value>) -> Self {
        let defaults = Self::default();
        let Some(p) = params else {
            return defaults;
        };
        Self {
            shuffle: p.get("shuffle").and_then(Value::as_bool).unwrap_or(false),
            avoid_last: p
                .get("avoid_last")
                .and_then(Value::as_u64)
                .map_or(defaults.avoid_last, |n| n.clamp(1, 8) as u8),
            weights: p
                .get("weights")
                .and_then(Value::as_array)
                .map(|w| {
                    w.iter()
                        .map(|v| v.as_f64().unwrap_or(1.0).max(0.0) as f32)
                        .collect()
                })
                .unwrap_or_default(),
            remember: p.get("remember").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    /// Clip `index`'s weight.
    pub fn weight(&self, index: usize) -> f32 {
        self.weights.get(index).copied().unwrap_or(1.0)
    }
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
            behavior_params: None,
            compiled_conditional: None,
            crossfade_curve: CrossfadeCurve::default(),
            random: RandomSettings::default(),
            link: None,
        }
    }

    /// Set behavior parameters (export JSON form) and compile them for playback.
    pub fn set_behavior_params(&mut self, params: Option<Value>) {
        self.compiled_conditional = params
            .as_ref()
            .filter(|p| p.get("rules").is_some())
            .map(CompiledConditional::from_params);
        self.random = RandomSettings::from_params(params.as_ref());
        self.crossfade_curve = CrossfadeCurve::from_name(
            params
                .as_ref()
                .and_then(|p| p.get("curve"))
                .and_then(Value::as_str),
            CrossfadeCurve::Linear,
        );
        self.behavior_params = params;
    }

    /// Compiled conditional rules, if the behavior parameters have any.
    pub fn conditional(&self) -> Option<&CompiledConditional> {
        self.compiled_conditional.as_ref()
    }

    /// How it chooses when the element is Random.
    pub fn random(&self) -> &RandomSettings {
        &self.random
    }

    /// Curve used when the element is a Crossfade.
    pub fn crossfade_curve(&self) -> CrossfadeCurve {
        self.crossfade_curve
    }

    /// A copy of this element with a new ID and name. Its clips are copied too (sharing their
    /// audio), each given an ID from `next_clip_id`.
    pub fn duplicate(&self, id: u64, name: String, mut next_clip_id: impl FnMut() -> u64) -> Self {
        let mut copy = self.clone();
        copy.id = id;
        copy.name = name;
        for clip in &mut copy.clips {
            clip.id = next_clip_id();
            clip.element_id = id;
        }
        copy
    }

    /// End of the element on the timeline (exclusive).
    pub fn end_samples(&self) -> u64 {
        self.start_time_samples
            .saturating_add(self.duration_samples)
    }

    /// True if `playhead` falls inside the element's time span.
    pub fn contains(&self, playhead: u64) -> bool {
        playhead >= self.start_time_samples && playhead < self.end_samples()
    }

    /// Add a clip to this element
    pub fn add_clip(&mut self, clip: Clip) {
        self.clips.push(clip);
    }

    /// Remove a clip by ID
    pub fn remove_clip(&mut self, clip_id: u64) -> Option<Clip> {
        let pos = self.clips.iter().position(|c| c.id == clip_id)?;
        Some(self.clips.remove(pos))
    }

    /// Names of the engine parameters this element's conditional rules read.
    pub fn parameter_keys(&self) -> impl Iterator<Item = &str> {
        self.compiled_conditional
            .iter()
            .flat_map(|c| c.rules.iter())
            .filter_map(|r| match &r.predicate {
                CompiledPredicate::ExternalParamCmp { key, .. } => Some(key.as_str()),
                _ => None,
            })
    }

    /// Find a clip by ID
    pub fn find_clip_mut(&mut self, clip_id: u64) -> Option<&mut Clip> {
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
    /// False while the clip's bank is unloaded (no audio in memory).
    pub is_loaded: bool,
    /// Where in its audio file the clip starts, and the file's whole length.
    pub source_offset_samples: u64,
    pub source_length_samples: u64,
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
    pub fade_curve: CrossfadeCurve,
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
    /// Elements with the same link share their contents (see [`Element::link`]).
    pub link: Option<u64>,
}

impl From<&Clip> for ClipInfo {
    fn from(clip: &Clip) -> Self {
        Self {
            id: clip.id,
            element_id: clip.element_id,
            asset_id: clip.asset_id.clone(),
            name: clip.name.clone(),
            element_offset_samples: clip.element_offset_samples,
            length_samples: clip.len_samples(),
            gain_db: clip.gain_db(),
            is_loaded: clip.data.is_some(),
            source_offset_samples: clip.source_offset_samples,
            source_length_samples: clip.source_length_samples,
            fade_in_samples: clip.fade_in_samples,
            fade_out_samples: clip.fade_out_samples,
            fade_curve: clip.fade_curve,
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
            link: element.link,
        }
    }
}

// ------- Conditional rules, compiled for playback -------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionalStrategy {
    /// The first matching rule (by priority) picks one clip.
    FirstMatch,
    /// Every matching rule's clip plays, mixed by rule weight.
    Weighted,
    /// Every matching rule's clip plays at equal level.
    AllPass,
}

#[derive(Debug, Clone)]
pub struct CompiledConditional {
    pub strategy: ConditionalStrategy,
    pub default_clip: Option<u32>,
    pub rules: Vec<CompiledRule>,
    pub switch: ConditionalSwitch,
}

/// How a Conditional element moves to other clips when its rules choose differently
/// partway through a pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConditionalSwitch {
    /// Length of the crossfade in milliseconds (0 cuts).
    pub fade_ms: u32,
    pub curve: CrossfadeCurve,
    /// Whether parameter rules read the parameters' values as each pass starts, so a change
    /// is heard at the next pass, instead of at once.
    pub at_next_pass: bool,
}

impl Default for ConditionalSwitch {
    fn default() -> Self {
        Self {
            fade_ms: opentone_format::behavior::DEFAULT_SWITCH_FADE_MS,
            curve: CrossfadeCurve::EqualPower,
            at_next_pass: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    /// Where the rule is in the list as written (first-match rules are kept sorted by
    /// priority instead).
    pub index: usize,
    pub target_clip: u32,
    pub weight: f32,
    pub priority: u8,
    pub predicate: CompiledPredicate,
}

#[derive(Debug, Clone)]
pub enum CompiledPredicate {
    Always,
    PlayheadRange {
        start: u64,
        end: u64,
    },
    LoopCountModulo {
        modulo: u32,
        equals: u32,
    },
    RandomChance {
        probability: f32,
    },
    /// Compares the engine parameter `key` (see `EngineMessage::SetParameter`) with `value`.
    ExternalParamCmp {
        key: String,
        op: CmpOp,
        value: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Ne,
}

impl CompiledConditional {
    /// Compile conditional params JSON (export format):
    /// `{ strategy, default_clip, rules: [{ target_clip, predicate: {kind, ...}, weight?, priority? }] }`.
    pub fn from_params(params: &Value) -> Self {
        let strategy = match params.get("strategy").and_then(Value::as_str) {
            Some("Weighted") => ConditionalStrategy::Weighted,
            Some("AllPass") => ConditionalStrategy::AllPass,
            _ => ConditionalStrategy::FirstMatch,
        };
        let default_clip = params
            .get("default_clip")
            .and_then(Value::as_u64)
            .map(|v| v as u32);
        let mut rules: Vec<CompiledRule> = params
            .get("rules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, r)| CompiledRule {
                index,
                target_clip: r.get("target_clip").and_then(Value::as_u64).unwrap_or(0) as u32,
                weight: r
                    .get("weight")
                    .and_then(Value::as_f64)
                    .map_or(1.0, |f| f as f32),
                priority: r
                    .get("priority")
                    .and_then(Value::as_u64)
                    .map_or(0, |v| v as u8),
                predicate: CompiledPredicate::from_json(r.get("predicate").unwrap_or(&Value::Null)),
            })
            .collect();
        if strategy == ConditionalStrategy::FirstMatch {
            rules.sort_by_key(|r| r.priority); // stable: equal priorities keep file order
        }
        let defaults = ConditionalSwitch::default();
        let switch = ConditionalSwitch {
            fade_ms: params
                .get("switch_fade_ms")
                .and_then(Value::as_u64)
                .map_or(defaults.fade_ms, |ms| ms.min(u32::MAX as u64) as u32),
            curve: CrossfadeCurve::from_name(
                params.get("switch_curve").and_then(Value::as_str),
                defaults.curve,
            ),
            at_next_pass: params.get("switch_on").and_then(Value::as_str) == Some("NextPass"),
        };
        Self {
            strategy,
            default_clip,
            rules,
            switch,
        }
    }
}

/// How a conditional rule stands with the parameters' current values, as an editor shows
/// it. Rules that depend on the playhead, the pass or chance are decided as the element
/// plays; the rest can be judged now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleStanding {
    /// It holds and its clip plays: the first that holds (first match), or one of the clips
    /// mixed.
    Plays,
    /// It holds and plays unless a rule tried before it, decided as the element plays,
    /// holds first (first match).
    PlaysUnlessEarlier,
    /// It holds, but another rule plays instead: one tried before it (first match), or the
    /// mix is full.
    Outranked,
    /// Whether it holds is decided as the element plays, but a rule tried before it is sure
    /// to hold, so it never gets the chance (first match).
    Unreached,
    /// It does not hold.
    Fails,
    /// Whether it holds is decided as the element plays.
    DecidedInPlay,
    /// Its clip does not exist, so it never plays.
    NoClip,
}

/// Whether the clip played when no rule holds (the "otherwise" clip) plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackStanding {
    Plays,
    /// A rule plays instead.
    Unused,
    /// It plays unless a rule decided as the element plays holds.
    DecidedInPlay,
}

impl CompiledConditional {
    /// Each rule's standing, in the order the rules were written, and the fallback's, with
    /// `param` giving each parameter's value and the element holding `clips` clips. Follows
    /// what playback does (`CueGraph`), for the rules that can be judged without playing.
    pub fn standings(
        &self,
        param: impl Fn(&str) -> f32,
        clips: usize,
    ) -> (Vec<RuleStanding>, FallbackStanding) {
        let first_match = self.strategy == ConditionalStrategy::FirstMatch;
        let mut standings = vec![RuleStanding::Fails; self.rules.len()];
        // The clips sure to play, each once (rules for a clip already playing add weight).
        let mut playing: Vec<u32> = Vec::new();
        let mut undecided_before = false;
        for rule in &self.rules {
            let full = if first_match {
                !playing.is_empty()
            } else {
                !playing.contains(&rule.target_clip)
                    && playing.len() >= crate::graph::MAX_ACTIVE_CLIPS
            };
            let standing = if rule.target_clip as usize >= clips {
                RuleStanding::NoClip
            } else {
                match rule.predicate.holds_now(&param) {
                    Some(false) => RuleStanding::Fails,
                    // Whatever it decides in play, an earlier rule sure to match wins.
                    None if first_match && full => RuleStanding::Unreached,
                    None => {
                        undecided_before = true;
                        RuleStanding::DecidedInPlay
                    }
                    Some(true) if full => RuleStanding::Outranked,
                    Some(true) => {
                        if !playing.contains(&rule.target_clip) {
                            playing.push(rule.target_clip);
                        }
                        if first_match && undecided_before {
                            RuleStanding::PlaysUnlessEarlier
                        } else {
                            RuleStanding::Plays
                        }
                    }
                }
            };
            if let Some(slot) = standings.get_mut(rule.index) {
                *slot = standing;
            }
        }
        let fallback = if !playing.is_empty() {
            FallbackStanding::Unused
        } else if undecided_before {
            FallbackStanding::DecidedInPlay
        } else {
            FallbackStanding::Plays
        };
        (standings, fallback)
    }
}

impl CompiledPredicate {
    /// Whether the predicate holds whatever the playhead, the pass and chance, given the
    /// parameters' values: `None` if that is decided as the element plays.
    pub fn holds_now(&self, param: impl Fn(&str) -> f32) -> Option<bool> {
        match self {
            Self::Always => Some(true),
            Self::ExternalParamCmp { key, op, value } => Some(op.compare(param(key), *value)),
            Self::RandomChance { probability } if *probability <= 0.0 => Some(false),
            Self::RandomChance { probability } if *probability >= 1.0 => Some(true),
            // A remainder never reaches the modulo (nor anything, modulo 0).
            Self::LoopCountModulo { modulo, equals } if equals >= modulo => Some(false),
            Self::LoopCountModulo { modulo: 1, .. } => Some(true),
            Self::PlayheadRange { start, end } if start >= end => Some(false),
            _ => None,
        }
    }

    pub fn from_json(v: &Value) -> Self {
        let kind = v.get("kind").and_then(Value::as_str).unwrap_or("Always");
        match kind {
            "PlayheadRange" => Self::PlayheadRange {
                start: v.get("start").and_then(Value::as_u64).unwrap_or(0),
                end: v.get("end").and_then(Value::as_u64).unwrap_or(0),
            },
            "LoopCountModulo" => Self::LoopCountModulo {
                modulo: v.get("modulo").and_then(Value::as_u64).unwrap_or(1) as u32,
                equals: v.get("equals").and_then(Value::as_u64).unwrap_or(0) as u32,
            },
            "RandomChance" => Self::RandomChance {
                probability: v
                    .get("probability")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0) as f32,
            },
            "ExternalParamCmp" => {
                let op = match v.get("op").and_then(Value::as_str).unwrap_or("Eq") {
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
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    op,
                    value: v.get("value").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                }
            }
            _ => Self::Always,
        }
    }

    /// Evaluate at `playhead` on pass `loop_count`. `chance` is this rule's random draw for
    /// the pass, uniform in `[0, 1)`; `param` is the current value of the parameter an
    /// `ExternalParamCmp` names (parameters that were never set read as 0).
    pub fn evaluate(&self, playhead: u64, loop_count: u32, chance: f32, param: f32) -> bool {
        match self {
            CompiledPredicate::Always => true,
            CompiledPredicate::PlayheadRange { start, end } => {
                playhead >= *start && playhead < *end
            }
            CompiledPredicate::LoopCountModulo { modulo, equals } => {
                *modulo != 0 && loop_count % *modulo == *equals
            }
            CompiledPredicate::RandomChance { probability } => chance < *probability,
            CompiledPredicate::ExternalParamCmp { op, value, .. } => op.compare(param, *value),
        }
    }
}

impl CmpOp {
    pub fn compare(self, a: f32, b: f32) -> bool {
        match self {
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Eq => a == b,
            CmpOp::Ge => a >= b,
            CmpOp::Gt => a > b,
            CmpOp::Ne => a != b,
        }
    }
}
