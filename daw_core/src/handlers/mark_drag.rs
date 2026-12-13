//! Dragging a marker, tempo marker or jump region along the ruler: the edits sent as the
//! drag goes on, as one undo step.

use opentone_runtime::{AudioEngineHandle, EngineMessage, Jump, TempoMarker};

use crate::state::DawState;

/// Which kind of thing on the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Marker,
    Jump,
    Tempo,
}

/// A marker or jump region being dragged.
#[derive(Debug, Clone)]
pub enum MarkDrag {
    Marker {
        id: u64,
        name: String,
        /// Its position when the drag began.
        from: u64,
        /// The position last sent, if any yet.
        sent: Option<u64>,
    },
    Tempo {
        /// The tempo marker when the drag began.
        from: TempoMarker,
        /// The position last sent, if any yet.
        sent: Option<u64>,
    },
    Jump {
        /// The region when the drag began.
        from: Jump,
        part: JumpPart,
        /// The `(start, end)` last sent, if any yet.
        sent: Option<(u64, u64)>,
    },
}

/// The part of a jump region a drag takes hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpPart {
    Start,
    End,
    /// The whole region moves.
    Body,
}

/// The part of a jump region drawn from `left` to `right` (window x) that a press at `x`
/// takes: an edge within `grab` of it, the nearer, and the end on a tie, so a region
/// squeezed to nothing can be pulled out again; else its body.
pub fn jump_part(x: f32, left: f32, right: f32, grab: f32) -> JumpPart {
    let (to_start, to_end) = ((x - left).abs(), (x - right).abs());
    if to_end <= grab && to_end <= to_start {
        JumpPart::End
    } else if to_start <= grab {
        JumpPart::Start
    } else {
        JumpPart::Body
    }
}

/// Whether the drag has sent an edit yet: later ones join its undo step.
fn drag_sent(drag: &MarkDrag) -> bool {
    match drag {
        MarkDrag::Marker { sent, .. } | MarkDrag::Tempo { sent, .. } => sent.is_some(),
        MarkDrag::Jump { sent, .. } => sent.is_some(),
    }
}

/// Send what the drag has reached with the pointer `delta` samples from where it was
/// pressed, if that changed.
pub fn send(state: &mut DawState, engine: &mut AudioEngineHandle, delta: i64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let snapper = state.snapper();
    let snap = |pos: i64| snapper.snap(pos).max(0) as u64;
    let Some(drag) = &mut state.interaction.mark_drag else {
        return;
    };
    let continues = drag_sent(drag);
    let message = match drag {
        MarkDrag::Marker {
            id,
            name,
            from,
            sent,
        } => {
            let position = snap(*from as i64 + delta);
            if *sent == Some(position) || (sent.is_none() && position == *from) {
                return;
            }
            *sent = Some(position);
            EngineMessage::SetMarker {
                bank_id,
                cue_id,
                marker_id: *id,
                name: name.clone(),
                position,
            }
        }
        MarkDrag::Tempo { from, sent } => {
            let position = snap(from.position as i64 + delta);
            if *sent == Some(position) || (sent.is_none() && position == from.position) {
                return;
            }
            *sent = Some(position);
            EngineMessage::SetTempoMarker {
                bank_id,
                cue_id,
                tempo: TempoMarker {
                    position,
                    ..from.clone()
                },
            }
        }
        MarkDrag::Jump { from, part, sent } => {
            let (start, end) = match part {
                JumpPart::Start => (
                    snap(from.start as i64 + delta).min(from.end.saturating_sub(1)),
                    from.end,
                ),
                JumpPart::End => (
                    from.start,
                    snap(from.end as i64 + delta).max(from.start.saturating_add(1)),
                ),
                JumpPart::Body => {
                    let start = snap(from.start as i64 + delta);
                    (
                        start,
                        start.saturating_add(from.end.saturating_sub(from.start)),
                    )
                }
            };
            if *sent == Some((start, end))
                || (sent.is_none() && (start, end) == (from.start, from.end))
            {
                return;
            }
            *sent = Some((start, end));
            EngineMessage::SetJump {
                bank_id,
                cue_id,
                jump: Jump {
                    start,
                    end,
                    ..from.clone()
                },
            }
        }
    };
    if continues {
        engine.continue_undo_step();
    }
    engine.send(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_takes_the_nearer_edge_and_a_squeezed_region_its_end() {
        assert_eq!(jump_part(101.0, 100.0, 200.0, 5.0), JumpPart::Start);
        assert_eq!(jump_part(198.0, 100.0, 200.0, 5.0), JumpPart::End);
        assert_eq!(jump_part(150.0, 100.0, 200.0, 5.0), JumpPart::Body);
        // A region of one sample, drawn 2 px wide: pulled from anywhere on it, its end comes.
        assert_eq!(jump_part(100.0, 100.0, 102.0, 5.0), JumpPart::Start);
        assert_eq!(jump_part(101.0, 100.0, 102.0, 5.0), JumpPart::End);
        assert_eq!(jump_part(100.0, 100.0, 100.0, 5.0), JumpPart::End);
    }
}
