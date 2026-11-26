//! Points and regions on a cue's timeline that playback acts on: markers placed by ear, jump
//! regions (loops and jumps that hold while a parameter says so), and where a change of cue
//! leaves this cue and enters the next.

use crate::element::element::CmpOp;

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
    NextMarker { named: Option<String> },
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
    NextMarker { named: Option<String> },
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
}

// ------- Conversion to and from the file formats -------

use file_format::project::model as file;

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
        }
    }
}

impl From<&EnterAt> for file::EnterAt {
    fn from(entry: &EnterAt) -> Self {
        match entry {
            EnterAt::Start => file::EnterAt::Start,
            EnterAt::Marker(name) => file::EnterAt::Marker(name.clone()),
            EnterAt::SamePosition => file::EnterAt::SamePosition,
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
            },
            to: match &self.to {
                JumpTo::Start => file::JumpTo::Start,
                JumpTo::Marker(name) => file::JumpTo::Marker(name.clone()),
            },
        }
    }
}

impl crate::Cue {
    /// Take the markers, jump regions and change-of-cue settings from a file, positions
    /// passed through `scale` (from the file's sample rate to the engine's).
    pub fn set_timeline_from_file(
        &mut self,
        markers: &[file::CueMarker],
        jumps: &[file::CueJump],
        exit: &file::ExitAt,
        entry: &file::EnterAt,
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
        self.exit = exit.into();
        self.entry = entry.into();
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
