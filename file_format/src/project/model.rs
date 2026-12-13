use crate::LoadPriority;
use crate::version::ProjectFileVersion;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: ProjectFileVersion,
    pub session: ProjectSession,
    pub ui_state: Option<UiState>,
    pub metadata: Option<ProjectMetadata>,
    pub assets: Vec<ProjectAsset>,
    pub extras: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSession {
    pub sample_rate: u32,
    pub banks: Vec<ProjectBank>,
    /// Definitions of the engine parameters conditional rules read (added in project
    /// format 1.7; older files have none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ProjectParameter>,
    /// Linear gain of everything the engine plays (added in project format 1.8).
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    /// Length of the fade when playback stops, pauses, switches cue or resumes partway
    /// through a cue, in milliseconds (added in project format 1.8).
    #[serde(default = "default_fade_ms")]
    pub fade_ms: u32,
    /// How the music and beds dip while the game asks (added in project format 1.12, as are
    /// the fields below).
    #[serde(default, skip_serializing_if = "is_default")]
    pub duck: DuckingSettings,
    /// Labelled values of parameters a game may set by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameter_labels: Vec<ParameterLabels>,
    /// Named states a game sets, each playing a cue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_groups: Vec<ProjectStateGroup>,
    /// Named mixer buses (added in project format 1.15; older files default to Music and SFX).
    #[serde(default = "default_project_buses")]
    pub buses: Vec<ProjectBus>,
}

/// Default mixer bus name for cues (also used when upgrading older projects).
pub const DEFAULT_BUS_NAME: &str = "Music";

/// Default name for the SFX mixer bus seeded on new sessions.
pub const DEFAULT_SFX_BUS_NAME: &str = "SFX";

pub fn default_bus_name() -> String {
    DEFAULT_BUS_NAME.to_string()
}

fn is_default_bus(name: &str) -> bool {
    name.is_empty() || name == DEFAULT_BUS_NAME
}

fn default_true() -> bool {
    true
}

/// A named mixer bus in a project file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectBus {
    pub name: String,
    #[serde(default = "default_master_volume")]
    pub volume: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default = "default_true")]
    pub ducks: bool,
}

/// The default buses seeded on new sessions and projects predating bus support.
pub fn default_project_buses() -> Vec<ProjectBus> {
    vec![
        ProjectBus {
            name: DEFAULT_BUS_NAME.to_string(),
            volume: 1.0,
            mute: false,
            ducks: true,
        },
        ProjectBus {
            name: DEFAULT_SFX_BUS_NAME.to_string(),
            volume: 1.0,
            mute: false,
            ducks: false,
        },
    ]
}

/// How the music and beds dip while the game asks. Shared with the export.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DuckingSettings {
    pub depth_db: f32,
    pub attack_ms: u32,
    pub release_ms: u32,
}

impl Default for DuckingSettings {
    fn default() -> Self {
        Self {
            depth_db: -12.0,
            attack_ms: 150,
            release_ms: 600,
        }
    }
}

/// A parameter's labelled values. Shared with the export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParameterLabels {
    pub name: String,
    pub labels: Vec<(String, f32)>,
}

/// Which voice a state group's cues play on. Shared with the export.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum StateVoiceFile {
    #[default]
    Music,
    Bed(String),
}

/// A set of states of which one holds at a time, each naming the cue it plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectStateGroup {
    pub name: String,
    pub voice: StateVoiceFile,
    pub states: Vec<ProjectNamedState>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectNamedState {
    pub name: String,
    pub cue: Option<CueRef>,
}

/// Master volume of projects that predate it.
pub fn default_master_volume() -> f32 {
    1.0
}

/// Fade length of projects that predate it, and of new sessions.
pub fn default_fade_ms() -> u32 {
    100
}

/// An engine parameter's definition: the value it has until a game sets it, the range set
/// values are kept in, and how fast the music follows a value set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectParameter {
    pub name: String,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    /// Units per second the value the music reads rises at towards a higher value set; 0
    /// (the default, and all there was before project format 1.9) jumps there.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rise: f32,
    /// Units per second it falls at towards a lower value set; 0 jumps there.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fall: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectBank {
    pub name: String,
    pub cues: Vec<ProjectCue>,
    /// When a game loads the bank (added in project format 1.8; older banks are Essential,
    /// loaded with the export, as all banks were).
    #[serde(default = "essential")]
    pub load_priority: LoadPriority,
}

fn essential() -> LoadPriority {
    LoadPriority::Essential
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCue {
    pub name: String,
    pub layers: Vec<ProjectLayer>,
    pub loop_enabled: Option<bool>,
    pub loop_start: Option<u64>,
    pub loop_end: Option<u64>,
    /// Named points on the timeline (added in project format 1.10, as are the fields below).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<CueMarker>,
    /// Regions that loop or jump while a condition holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jumps: Vec<CueJump>,
    /// When a change to another cue leaves this one, as project format 1.10 wrote it (read
    /// into `leave`; never written).
    #[serde(default, skip_serializing)]
    pub exit: ExitAt,
    /// Where a change to this cue enters it, as project format 1.10 wrote it (read into
    /// `enter`; never written).
    #[serde(default, skip_serializing)]
    pub entry: EnterAt,
    /// How a change to another cue leaves this one (added in project format 1.11, as are the
    /// fields below).
    #[serde(default, skip_serializing_if = "is_default")]
    pub leave: CueLeave,
    /// How a change to this cue enters it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub enter: CueEnter,
    /// How it plays as a stinger.
    #[serde(default, skip_serializing_if = "is_default")]
    pub stinger: CueStinger,
    /// How changes to particular cues go.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<ProjectCueRule>,
    /// The tempo map (added in project format 1.13).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tempo: Vec<CueTempo>,
    /// Name of the mixer bus this cue routes to (added in project format 1.15; default `"Music"`).
    #[serde(default = "default_bus_name", skip_serializing_if = "is_default_bus")]
    pub bus: String,
    /// Per-cue SFX playback settings (added in project format 1.15).
    #[serde(default, skip_serializing_if = "is_default")]
    pub sfx: CueSfx,
}

impl ProjectCue {
    /// Move format 1.10's `exit` and `entry` into `leave` and `enter`, which later formats
    /// write instead: left where they were, they would be dropped on saving, and passed over
    /// once anything else in `leave` or `enter` changed.
    pub(crate) fn upgrade_exit_and_entry(&mut self) {
        let exit = std::mem::take(&mut self.exit);
        if self.leave == CueLeave::default() {
            self.leave.exit = exit;
        }
        let entry = std::mem::take(&mut self.entry);
        if self.enter == CueEnter::default() {
            self.enter.entry = entry;
        }
    }

    /// How a change leaves it, from a file of any format.
    pub fn effective_leave(&self) -> CueLeave {
        if self.leave == CueLeave::default() {
            CueLeave {
                exit: self.exit.clone(),
                ..CueLeave::default()
            }
        } else {
            self.leave.clone()
        }
    }

    /// How a change enters it, from a file of any format.
    pub fn effective_enter(&self) -> CueEnter {
        if self.enter == CueEnter::default() {
            CueEnter {
                entry: self.entry.clone(),
                ..CueEnter::default()
            }
        } else {
            self.enter.clone()
        }
    }
}

/// How a change to another cue leaves a cue.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueLeave {
    pub exit: ExitAt,
    /// `None`: the session's fade time.
    pub fade_out_ms: Option<u32>,
    pub fade_out_curve: FadeCurve,
    pub tail_ms: u32,
}

/// How a change to a cue enters it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueEnter {
    pub entry: EnterAt,
    /// The marker its pickup starts at.
    pub pickup_from: Option<String>,
    pub fade_in_ms: u32,
    pub fade_in_curve: FadeCurve,
}

/// How a cue plays as a stinger.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueStinger {
    pub at: StingerAt,
    pub not_within_ms: u32,
}

/// Policy when triggering an SFX cue would exceed its instance cap or the SFX voice pool.
/// Shared with the export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceSteal {
    /// Stop the oldest active instance to make room.
    #[default]
    Oldest,
    /// Stop the quietest active instance to make room.
    Quietest,
    /// Refuse the new trigger.
    Reject,
}

/// Per-cue SFX playback settings (polyphony cap, stealing, cooldown, and random pitch/gain
/// scatter). Shared with the export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueSfx {
    /// Maximum concurrent instances of this cue (`0` = unlimited).
    #[serde(default)]
    pub max_instances: u8,
    /// What happens when `max_instances` (or the SFX voice pool) is reached.
    #[serde(default)]
    pub steal: VoiceSteal,
    /// Minimum re-trigger interval in milliseconds (`0` = no cooldown).
    #[serde(default)]
    pub cooldown_ms: u32,
    /// Random pitch scatter range in semitones `(min, max)` rolled per trigger.
    #[serde(default)]
    pub pitch_range_semitones: (f32, f32),
    /// Random gain scatter range in decibels `(min, max)` rolled per trigger.
    #[serde(default)]
    pub gain_range_db: (f32, f32),
}

impl Default for CueSfx {
    fn default() -> Self {
        Self {
            max_instances: 0,
            steal: VoiceSteal::Oldest,
            cooldown_ms: 0,
            pitch_range_semitones: (0.0, 0.0),
            gain_range_db: (0.0, 0.0),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum StingerAt {
    #[default]
    Now,
    NextMarker {
        named: Option<String>,
    },
    NextBeat,
    NextBar,
}

/// A cue named by its bank and its own name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueRef {
    pub bank: String,
    pub cue: String,
}

/// How a change from a cue to a particular other cue goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectCueRule {
    pub to: CueRef,
    pub leave: Option<CueLeave>,
    pub enter: Option<CueEnter>,
    pub bridge: Option<CueRef>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A named point on a cue's timeline. These types are shared by the project file and the
/// runtime export, so they hold no serde attributes that a non-self-describing encoding
/// cannot read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueMarker {
    pub name: String,
    pub position: u64,
}

/// A region in which the playhead jumps while a condition holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueJump {
    pub start: u64,
    pub end: u64,
    /// `None`: always.
    pub condition: Option<JumpCondition>,
    pub at: JumpAt,
    pub to: JumpTo,
}

/// An engine parameter compared with a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JumpCondition {
    pub key: String,
    pub op: CmpOp,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JumpAt {
    End,
    NextMarker { named: Option<String> },
    NextBeat,
    NextBar,
}

/// A tempo marker: from its position on, beats at `bpm` in bars of the metre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueTempo {
    pub position: u64,
    pub bpm: f64,
    pub beats_per_bar: u32,
    pub beat_unit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JumpTo {
    Start,
    Marker(String),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum ExitAt {
    #[default]
    Now,
    NextMarker {
        named: Option<String>,
    },
    NextBeat,
    NextBar,
    LoopEnd,
    CueEnd,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum EnterAt {
    #[default]
    Start,
    Marker(String),
    SamePosition,
    ResumePosition,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectLayer {
    /// Display name (added in project format 1.5; older files omit it)
    pub name: Option<String>,
    pub elements: Vec<ProjectElement>,
    pub volume: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// An engine parameter the volume follows (added in project format 1.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_curve: Option<ProjectVolumeCurve>,
    /// Effects, in the order the sound goes through them (added in project format 1.13).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<TrackEffect>,
}

/// An effect on a track. Times are in milliseconds and frequencies in hertz, so nothing
/// depends on the sample rate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackEffect {
    pub kind: EffectSpec,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Settings following engine parameters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow: Vec<EffectFollow>,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EffectSpec {
    LowPass {
        cutoff_hz: f32,
        q: f32,
    },
    HighPass {
        cutoff_hz: f32,
        q: f32,
    },
    /// A low shelf at 200 Hz, a peak at `mid_hz` and a high shelf at 4 kHz.
    Eq3 {
        low_db: f32,
        mid_db: f32,
        mid_hz: f32,
        high_db: f32,
    },
    Delay {
        time_ms: f32,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        size: f32,
        damping: f32,
        mix: f32,
    },
}

/// A setting of an effect following an engine parameter: points of (parameter value, setting
/// value), joined linearly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectFollow {
    pub setting: String,
    pub parameter: String,
    pub points: Vec<(f32, f32)>,
}

/// How a track's volume follows an engine parameter: points of (parameter value, gain),
/// joined evenly in decibels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectVolumeCurve {
    pub parameter: String,
    pub points: Vec<CurvePoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    /// The parameter's value.
    pub value: f32,
    /// Gain in decibels (ignored when `silent`).
    pub gain_db: f32,
    /// Silence: a gain of minus infinity, which JSON cannot hold. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

impl ProjectVolumeCurve {
    /// A curve through `points` of (parameter value, gain in decibels, minus infinity for
    /// silence).
    pub fn new(parameter: impl Into<String>, points: impl IntoIterator<Item = (f32, f32)>) -> Self {
        Self {
            parameter: parameter.into(),
            points: points
                .into_iter()
                .map(|(value, gain_db)| CurvePoint {
                    value,
                    gain_db: if gain_db.is_finite() { gain_db } else { 0.0 },
                    silent: gain_db == f32::NEG_INFINITY,
                })
                .collect(),
        }
    }

    /// The points as (parameter value, gain in decibels, minus infinity for silence).
    pub fn points_db(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.points.iter().map(|p| {
            let db = if p.silent {
                f32::NEG_INFINITY
            } else {
                p.gain_db
            };
            (p.value, db)
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectElement {
    pub name: String,
    pub behavior: ElementPlaybackMode,
    pub start_time_samples: u64,
    pub duration_samples: u64,
    pub clips: Vec<ProjectClip>,
    /// How a Random element chooses (added in project format 1.13; none: the defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random: Option<RandomSpec>,
    /// Elements with the same link share their contents (added in project format 1.13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u64>,
}

/// How a Random element chooses its next clip. Unset fields take the defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RandomSpec {
    /// Every clip plays once before any plays again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shuffle: bool,
    /// Not one of the last this many played (1 to 8; default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avoid_last: Option<u8>,
    /// How likely each clip is, in clip order (default 1 each).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<f32>,
    /// The history carries on across plays of the cue.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectClip {
    pub name: String,
    pub asset_path: String,
    pub element_offset_samples: u64,
    pub length_samples: u64,
    /// Gain in decibels; none means 0 dB.
    pub gain_db: Option<f32>,
    /// Silenced: a gain of minus infinity, which JSON cannot hold (`gain_db` is then
    /// ignored). Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
    /// Where in the audio file the clip starts (added in project format 1.9; before, clips
    /// started at the file's start). `length_samples` is then how much of the file it plays.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub source_offset_samples: u64,
    /// Fades at the clip's start and end (added in project format 1.9).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub fade_in_samples: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub fade_out_samples: u64,
    /// Shape of the fades (none: linear).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_curve: Option<FadeCurve>,
}

/// The shape of a clip's fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FadeCurve {
    #[default]
    Linear,
    EqualPower,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ElementPlaybackMode {
    Sequential,
    RoundRobin,
    Random,
    Crossfade(CrossfadeSpec),
    Conditional(ConditionalSpec),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossfadeSpec {
    /// `"Linear"` (the default) or `"EqualPower"`.
    pub curve: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionalSpec {
    pub strategy: ConditionStrategy,
    pub rules: Vec<ConditionRule>,
    pub default_clip: Option<u32>,
    /// How the element moves to other clips when its rules choose differently (added in
    /// project format 1.9).
    #[serde(default, skip_serializing_if = "SwitchSpec::is_default")]
    pub switch: SwitchSpec,
}

/// How a Conditional element moves to other clips when its rules choose differently
/// partway through a pass. Unset fields take the defaults below.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwitchSpec {
    /// Length of the crossfade, in milliseconds (default
    /// [`crate::behavior::DEFAULT_SWITCH_FADE_MS`]; 0 cuts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_ms: Option<u32>,
    /// `"Linear"` or `"EqualPower"` (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<String>,
    /// When a change of parameter is heard (default: now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<SwitchOn>,
}

impl SwitchSpec {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// When a Conditional element hears a parameter change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwitchOn {
    /// As soon as the parameter changes, crossfading to the new clip.
    Now,
    /// At the next pass through the element: parameters are read as a pass starts.
    NextPass,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionRule {
    pub predicate: ConditionPredicate,
    pub target_clip: u32,
    pub weight: Option<f32>,
    pub priority: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "args")]
pub enum ConditionPredicate {
    Always,
    PlayheadRange { start: u64, end: u64 },
    LoopCountModulo { modulo: u32, equals: u32 },
    RandomChance { probability: f32 },
    ExternalParamCmp { key: String, op: CmpOp, value: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Ne,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ConditionStrategy {
    FirstMatch,
    Weighted,
    AllPass,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectAsset {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiState {
    pub last_selected_cue: Option<String>,
    /// The bank of `last_selected_cue`, which cues of other banks may share the name of
    /// (added in project format 1.14; older files find the first cue of the name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_selected_bank: Option<String>,
    pub zoom: Option<f32>,
    pub snap_enabled: Option<bool>,
    pub snap_interval_samples: Option<u64>,
    /// Values the editor's parameter controls were set to, to try out rules (added in
    /// project format 1.7). Parameters left out read their default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameter_values: BTreeMap<String, f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMetadata {
    pub title: Option<String>,
    pub version: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub created_date: Option<String>,
    pub modified_date: Option<String>,
    pub tags: Option<Vec<String>>,
}
