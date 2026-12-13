//! Points and regions on a cue's timeline that playback acts on: markers placed by ear, jump
//! regions (loops and jumps that hold while a parameter says so), and where a change of cue
//! leaves this cue and enters the next.

use crate::element::CrossfadeCurve;
use crate::element::element::CmpOp;
use crate::{BankId, CueId};

/// A named point on a cue's timeline. Several markers may share a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub id: u64,
    pub name: String,
    /// Timeline position, in samples.
    pub position: u64,
}

/// A comparison of an engine parameter with a value.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamCondition {
    pub key: String,
    pub op: CmpOp,
    pub value: f32,
}

impl ParamCondition {
    /// Whether it holds with the parameter at `param`.
    pub fn holds(&self, param: f32) -> bool {
        self.op.compare(param, self.value)
    }
}

/// Where in its region a jump may happen.
#[derive(Debug, Clone, PartialEq)]
pub enum JumpAt {
    /// At the region's end.
    End,
    /// At the next marker inside the region (of this name, if given).
    NextMarker {
        named: Option<String>,
    },
    /// At the next beat, or bar line, inside the region (see [`TempoMarker`]).
    NextBeat,
    NextBar,
}

/// From its position on, the cue's beats fall evenly at this tempo and are grouped in bars of
/// this metre, until the next tempo marker. A tempo marker starts a bar.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMarker {
    pub id: u64,
    pub position: u64,
    /// Beats (of `beat_unit`) a minute; any positive number.
    pub bpm: f64,
    /// The metre: beats in a bar, and which note value a beat is (4: crotchets, 8: quavers).
    pub beats_per_bar: u32,
    pub beat_unit: u32,
}

/// A beat of a cue's tempo map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    pub position: u64,
    /// Bars count from 1 across the whole cue, beats from 1 within the bar.
    pub bar: u32,
    pub beat: u32,
}

/// The tempo markers that lay out beats (positive tempo), in order.
fn sorted_markers(tempo: &[TempoMarker]) -> Vec<&TempoMarker> {
    let mut markers: Vec<&TempoMarker> = tempo.iter().filter(|t| t.bpm > 0.0).collect();
    markers.sort_by_key(|t| t.position);
    markers
}

/// A marker's beat length in samples: no less than one, or a vast tempo would lay beats on
/// one spot forever.
fn beat_length(marker: &TempoMarker, sample_rate: u32) -> f64 {
    (60.0 * sample_rate as f64 / marker.bpm).max(1.0)
}

/// Where beat `k` from `marker` falls. A vast distance (a tempo near 0) saturates.
fn beat_position(marker: &TempoMarker, length: f64, k: u64) -> u64 {
    marker
        .position
        .saturating_add((k as f64 * length).round() as u64)
}

/// The beats the tempo markers `tempo` (any order) lay out before position `end`, at
/// `sample_rate`: none before the first marker.
pub fn beats(tempo: &[TempoMarker], sample_rate: u32, end: u64) -> Vec<Beat> {
    let markers = sorted_markers(tempo);
    let mut beats = Vec::new();
    let mut bar = 0u32;
    for (i, marker) in markers.iter().enumerate() {
        let until = markers
            .get(i + 1)
            .map_or(end, |next| next.position.min(end));
        let length = beat_length(marker, sample_rate);
        let per_bar = marker.beats_per_bar.max(1);
        let mut k = 0u64;
        loop {
            let position = beat_position(marker, length, k);
            if position >= until {
                break;
            }
            let beat = (k % per_bar as u64) as u32 + 1;
            if beat == 1 {
                bar += 1;
            }
            beats.push(Beat {
                position,
                bar,
                beat,
            });
            k += 1;
        }
    }
    beats
}

/// The beat (or, if `bars`, the bar line) of [`beats`] nearest `position`, the earlier of two
/// as near; the first marker's for a position before it. `None` with no markers. Works
/// anywhere on the timeline without laying out the beats before it.
pub fn nearest_beat(
    tempo: &[TempoMarker],
    sample_rate: u32,
    position: u64,
    bars: bool,
) -> Option<u64> {
    let markers = sorted_markers(tempo);
    // The marker whose beats `position` is among, or the first.
    let i = markers
        .partition_point(|m| m.position <= position)
        .saturating_sub(1);
    let marker = markers.get(i)?;
    let until = markers.get(i + 1).map_or(u64::MAX, |next| next.position);
    let length = beat_length(marker, sample_rate);
    let step = if bars {
        marker.beats_per_bar.max(1) as u64
    } else {
        1
    };
    // The step at or before `position`, give or take rounding, and those either side; and
    // the next marker, which starts a bar.
    let j = (position.saturating_sub(marker.position) as f64 / (length * step as f64)) as u64;
    let near = [j.checked_sub(1), Some(j), j.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|j| j.checked_mul(step))
        .map(|k| beat_position(marker, length, k))
        .filter(|&p| p < until)
        .chain(markers.get(i + 1).map(|next| next.position));
    near.min_by_key(|&p| (p.abs_diff(position), p))
}

/// Where a jump lands.
#[derive(Debug, Clone, PartialEq)]
pub enum JumpTo {
    /// The region's start: the region loops.
    Start,
    /// The first marker of this name (if the cue has none, the jump never happens).
    Marker(String),
}

/// A region of the timeline in which the playhead jumps, while a condition holds, when it
/// reaches an allowed point: a conditional loop (from its end back to its start) or a jump to
/// another part of the cue.
#[derive(Debug, Clone, PartialEq)]
pub struct Jump {
    pub id: u64,
    /// The region, `start` inclusive, `end` exclusive, in samples.
    pub start: u64,
    pub end: u64,
    /// `None`: always.
    pub condition: Option<ParamCondition>,
    pub at: JumpAt,
    pub to: JumpTo,
}

impl Jump {
    /// A region from `start` to `end` that loops always.
    pub fn new(id: u64, start: u64, end: u64) -> Self {
        Self {
            id,
            start: start.min(end),
            end: start.max(end),
            condition: None,
            at: JumpAt::End,
            to: JumpTo::Start,
        }
    }
}

/// When a change to another cue leaves this one.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ExitAt {
    /// At once (fading out over the session's fade time).
    #[default]
    Now,
    /// At the next marker the playhead reaches (of this name, if given); at once if there
    /// is none.
    NextMarker {
        named: Option<String>,
    },
    /// At the next beat, or bar line (see [`TempoMarker`]); at once if there is none.
    NextBeat,
    NextBar,
    /// At the end of the loop if the cue loops, else at the cue's end.
    LoopEnd,
    /// At the cue's end (if it loops past it, at the end of the loop).
    CueEnd,
}

/// Where a change to this cue enters it.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum EnterAt {
    #[default]
    Start,
    /// At the first marker of this name (the start if there is none).
    Marker(String),
    /// Where the cue being left had got to.
    SamePosition,
    /// Where this cue itself last exited (remembered on the audio thread until `Stop` or
    /// `clear_resume_position`).
    ResumePosition,
}

/// How a change to another cue leaves a cue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Leave {
    pub exit: ExitAt,
    /// How long the fade out takes, in milliseconds (`None`: the session's fade time).
    pub fade_out_ms: Option<u32>,
    pub fade_out_curve: CrossfadeCurve,
    /// How long the cue rings on past its exit point, in milliseconds; the fade out ends
    /// there.
    pub tail_ms: u32,
}

/// How a change to a cue enters it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Enter {
    pub entry: EnterAt,
    /// A marker where its pickup starts: from there to the entry plays ahead of the exit
    /// point, so that the entry lands on it.
    pub pickup_from: Option<String>,
    pub fade_in_ms: u32,
    pub fade_in_curve: CrossfadeCurve,
}

/// When a cue played as a stinger starts.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum StingerAt {
    #[default]
    Now,
    /// At the music's next marker (of this name, if given).
    NextMarker {
        named: Option<String>,
    },
    /// At the music's next beat, or bar line.
    NextBeat,
    NextBar,
}

/// How a cue plays as a stinger.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StingerSettings {
    pub at: StingerAt,
    /// A stinger of this cue asked for within this many milliseconds of the last is refused.
    pub not_within_ms: u32,
}

pub use opentone_format::project::model::VoiceSteal;

/// How a cue plays when triggered via [`crate::AudioEngineHandle::play_sfx`].
#[derive(Debug, Clone, PartialEq)]
pub struct SfxSettings {
    /// Maximum concurrent instances of this cue (`0` = unlimited).
    pub max_instances: u8,
    /// Policy when `max_instances` (or the SFX voice pool) is reached.
    pub steal: VoiceSteal,
    /// Minimum re-trigger interval in milliseconds (`0` = no cooldown).
    pub cooldown_ms: u32,
    /// Random pitch scatter range in semitones `(min, max)` rolled on each trigger.
    pub pitch_range_semitones: (f32, f32),
    /// Random gain scatter range in decibels `(min, max)` rolled on each trigger.
    pub gain_range_db: (f32, f32),
}

impl Default for SfxSettings {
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

impl From<&file::CueSfx> for SfxSettings {
    fn from(s: &file::CueSfx) -> Self {
        Self {
            max_instances: s.max_instances,
            steal: s.steal,
            cooldown_ms: s.cooldown_ms,
            pitch_range_semitones: s.pitch_range_semitones,
            gain_range_db: s.gain_range_db,
        }
    }
}

impl From<&SfxSettings> for file::CueSfx {
    fn from(s: &SfxSettings) -> Self {
        Self {
            max_instances: s.max_instances,
            steal: s.steal,
            cooldown_ms: s.cooldown_ms,
            pitch_range_semitones: s.pitch_range_semitones,
            gain_range_db: s.gain_range_db,
        }
    }
}

/// How a change from one cue to a particular other cue goes, overriding the two cues' own
/// settings.
#[derive(Debug, Clone, PartialEq)]
pub struct CueRule {
    /// The cue changed to.
    pub to: (BankId, CueId),
    /// In place of the leaving cue's own [`Leave`].
    pub leave: Option<Leave>,
    /// In place of the entering cue's own [`Enter`].
    pub enter: Option<Enter>,
    /// A cue played in between, from its entry to its end.
    pub bridge: Option<(BankId, CueId)>,
}

// ------- Conversion to and from the file formats -------

use opentone_format::project::model as file;

impl From<file::CmpOp> for CmpOp {
    fn from(op: file::CmpOp) -> Self {
        match op {
            file::CmpOp::Lt => CmpOp::Lt,
            file::CmpOp::Le => CmpOp::Le,
            file::CmpOp::Eq => CmpOp::Eq,
            file::CmpOp::Ge => CmpOp::Ge,
            file::CmpOp::Gt => CmpOp::Gt,
            file::CmpOp::Ne => CmpOp::Ne,
        }
    }
}

impl From<CmpOp> for file::CmpOp {
    fn from(op: CmpOp) -> Self {
        match op {
            CmpOp::Lt => file::CmpOp::Lt,
            CmpOp::Le => file::CmpOp::Le,
            CmpOp::Eq => file::CmpOp::Eq,
            CmpOp::Ge => file::CmpOp::Ge,
            CmpOp::Gt => file::CmpOp::Gt,
            CmpOp::Ne => file::CmpOp::Ne,
        }
    }
}

impl From<&file::ExitAt> for ExitAt {
    fn from(exit: &file::ExitAt) -> Self {
        match exit {
            file::ExitAt::Now => ExitAt::Now,
            file::ExitAt::NextMarker { named } => ExitAt::NextMarker {
                named: named.clone(),
            },
            file::ExitAt::NextBeat => ExitAt::NextBeat,
            file::ExitAt::NextBar => ExitAt::NextBar,
            file::ExitAt::LoopEnd => ExitAt::LoopEnd,
            file::ExitAt::CueEnd => ExitAt::CueEnd,
        }
    }
}

impl From<&ExitAt> for file::ExitAt {
    fn from(exit: &ExitAt) -> Self {
        match exit {
            ExitAt::Now => file::ExitAt::Now,
            ExitAt::NextMarker { named } => file::ExitAt::NextMarker {
                named: named.clone(),
            },
            ExitAt::NextBeat => file::ExitAt::NextBeat,
            ExitAt::NextBar => file::ExitAt::NextBar,
            ExitAt::LoopEnd => file::ExitAt::LoopEnd,
            ExitAt::CueEnd => file::ExitAt::CueEnd,
        }
    }
}

impl From<&file::EnterAt> for EnterAt {
    fn from(entry: &file::EnterAt) -> Self {
        match entry {
            file::EnterAt::Start => EnterAt::Start,
            file::EnterAt::Marker(name) => EnterAt::Marker(name.clone()),
            file::EnterAt::SamePosition => EnterAt::SamePosition,
            file::EnterAt::ResumePosition => EnterAt::ResumePosition,
        }
    }
}

impl From<&EnterAt> for file::EnterAt {
    fn from(entry: &EnterAt) -> Self {
        match entry {
            EnterAt::Start => file::EnterAt::Start,
            EnterAt::Marker(name) => file::EnterAt::Marker(name.clone()),
            EnterAt::SamePosition => file::EnterAt::SamePosition,
            EnterAt::ResumePosition => file::EnterAt::ResumePosition,
        }
    }
}

impl Jump {
    /// The region `jump` from a file, with ID `id` and positions passed through `scale`.
    pub fn from_file(id: u64, jump: &file::CueJump, scale: impl Fn(u64) -> u64) -> Self {
        Self {
            id,
            start: scale(jump.start.min(jump.end)),
            end: scale(jump.start.max(jump.end)),
            condition: jump.condition.as_ref().map(|c| ParamCondition {
                key: c.key.clone(),
                op: c.op.into(),
                value: c.value,
            }),
            at: match &jump.at {
                file::JumpAt::End => JumpAt::End,
                file::JumpAt::NextMarker { named } => JumpAt::NextMarker {
                    named: named.clone(),
                },
                file::JumpAt::NextBeat => JumpAt::NextBeat,
                file::JumpAt::NextBar => JumpAt::NextBar,
            },
            to: match &jump.to {
                file::JumpTo::Start => JumpTo::Start,
                file::JumpTo::Marker(name) => JumpTo::Marker(name.clone()),
            },
        }
    }

    pub fn to_file(&self) -> file::CueJump {
        file::CueJump {
            start: self.start,
            end: self.end,
            condition: self.condition.as_ref().map(|c| file::JumpCondition {
                key: c.key.clone(),
                op: c.op.into(),
                value: c.value,
            }),
            at: match &self.at {
                JumpAt::End => file::JumpAt::End,
                JumpAt::NextMarker { named } => file::JumpAt::NextMarker {
                    named: named.clone(),
                },
                JumpAt::NextBeat => file::JumpAt::NextBeat,
                JumpAt::NextBar => file::JumpAt::NextBar,
            },
            to: match &self.to {
                JumpTo::Start => file::JumpTo::Start,
                JumpTo::Marker(name) => file::JumpTo::Marker(name.clone()),
            },
        }
    }
}

impl crate::Cue {
    /// Take the markers, jump regions and change-of-cue and stinger settings from a file,
    /// positions passed through `scale` (from the file's sample rate to the engine's). Rules,
    /// which name other cues, are taken once every cue exists ([`CueRule::from_file`]).
    pub fn set_timeline_from_file(
        &mut self,
        markers: &[file::CueMarker],
        jumps: &[file::CueJump],
        leave: &file::CueLeave,
        enter: &file::CueEnter,
        stinger: &file::CueStinger,
        scale: impl Fn(u64) -> u64,
    ) {
        for marker in markers {
            let id = self.next_marker_id();
            self.markers.push(Marker {
                id,
                name: marker.name.clone(),
                position: scale(marker.position),
            });
        }
        for jump in jumps {
            let id = self.next_jump_id();
            self.jumps.push(Jump::from_file(id, jump, &scale));
        }
        self.leave = leave.into();
        self.enter = enter.into();
        self.stinger = stinger.into();
    }
}

fn curve_from_file(curve: file::FadeCurve) -> CrossfadeCurve {
    match curve {
        file::FadeCurve::Linear => CrossfadeCurve::Linear,
        file::FadeCurve::EqualPower => CrossfadeCurve::EqualPower,
    }
}

fn curve_to_file(curve: CrossfadeCurve) -> file::FadeCurve {
    match curve {
        CrossfadeCurve::Linear => file::FadeCurve::Linear,
        CrossfadeCurve::EqualPower => file::FadeCurve::EqualPower,
    }
}

impl From<&file::CueLeave> for Leave {
    fn from(leave: &file::CueLeave) -> Self {
        Self {
            exit: (&leave.exit).into(),
            fade_out_ms: leave.fade_out_ms,
            fade_out_curve: curve_from_file(leave.fade_out_curve),
            tail_ms: leave.tail_ms,
        }
    }
}

impl From<&Leave> for file::CueLeave {
    fn from(leave: &Leave) -> Self {
        Self {
            exit: (&leave.exit).into(),
            fade_out_ms: leave.fade_out_ms,
            fade_out_curve: curve_to_file(leave.fade_out_curve),
            tail_ms: leave.tail_ms,
        }
    }
}

impl From<&file::CueEnter> for Enter {
    fn from(enter: &file::CueEnter) -> Self {
        Self {
            entry: (&enter.entry).into(),
            pickup_from: enter.pickup_from.clone(),
            fade_in_ms: enter.fade_in_ms,
            fade_in_curve: curve_from_file(enter.fade_in_curve),
        }
    }
}

impl From<&Enter> for file::CueEnter {
    fn from(enter: &Enter) -> Self {
        Self {
            entry: (&enter.entry).into(),
            pickup_from: enter.pickup_from.clone(),
            fade_in_ms: enter.fade_in_ms,
            fade_in_curve: curve_to_file(enter.fade_in_curve),
        }
    }
}

impl From<&file::CueStinger> for StingerSettings {
    fn from(stinger: &file::CueStinger) -> Self {
        Self {
            at: match &stinger.at {
                file::StingerAt::Now => StingerAt::Now,
                file::StingerAt::NextMarker { named } => StingerAt::NextMarker {
                    named: named.clone(),
                },
                file::StingerAt::NextBeat => StingerAt::NextBeat,
                file::StingerAt::NextBar => StingerAt::NextBar,
            },
            not_within_ms: stinger.not_within_ms,
        }
    }
}

impl From<&StingerSettings> for file::CueStinger {
    fn from(stinger: &StingerSettings) -> Self {
        Self {
            at: match &stinger.at {
                StingerAt::Now => file::StingerAt::Now,
                StingerAt::NextMarker { named } => file::StingerAt::NextMarker {
                    named: named.clone(),
                },
                StingerAt::NextBeat => file::StingerAt::NextBeat,
                StingerAt::NextBar => file::StingerAt::NextBar,
            },
            not_within_ms: stinger.not_within_ms,
        }
    }
}

impl CueRule {
    /// A rule from a file, its cues found by `find` (`None` if the cue changed to is gone; a
    /// bridge that is gone is left out).
    pub fn from_file<R>(
        to: &R,
        leave: Option<&file::CueLeave>,
        enter: Option<&file::CueEnter>,
        bridge: Option<&R>,
        find: impl Fn(&R) -> Option<(BankId, CueId)>,
    ) -> Option<Self> {
        Some(Self {
            to: find(to)?,
            leave: leave.map(Leave::from),
            enter: enter.map(Enter::from),
            bridge: bridge.and_then(&find),
        })
    }
}

impl Marker {
    pub fn to_file(&self) -> file::CueMarker {
        file::CueMarker {
            name: self.name.clone(),
            position: self.position,
        }
    }
}

impl TempoMarker {
    pub fn to_file(&self) -> file::CueTempo {
        file::CueTempo {
            position: self.position,
            bpm: self.bpm,
            beats_per_bar: self.beats_per_bar,
            beat_unit: self.beat_unit,
        }
    }

    /// A tempo marker from a file, with ID `id`, its position passed through `scale`.
    pub fn from_file(id: u64, tempo: &file::CueTempo, scale: impl Fn(u64) -> u64) -> Self {
        Self {
            id,
            position: scale(tempo.position),
            bpm: if tempo.bpm.is_finite() && tempo.bpm > 0.0 {
                tempo.bpm
            } else {
                120.0
            },
            beats_per_bar: tempo.beats_per_bar.max(1),
            beat_unit: tempo.beat_unit.max(1),
        }
    }
}
