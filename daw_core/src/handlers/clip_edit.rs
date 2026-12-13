//! Trimming a clip by dragging its edges, and setting its fades by dragging the handles at
//! its top corners. Edits are sent while the drag goes on, as one undo step.

use opentone_runtime::{AudioEngineHandle, ClipInfo, EngineMessage};

use crate::state::DawState;
use crate::utils::geometry::{Pos, Rect};

/// How near an edge or fade handle the pointer must be to grab it, in pixels.
pub const GRAB_PIXELS: f32 = 5.0;
/// Height of the band along a clip's top where its fade handles are, in pixels.
pub const HANDLE_BAND: f32 = 10.0;

/// The part of a clip a drag takes hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPart {
    /// Its left edge: trims its start.
    Start,
    /// Its right edge: trims its end.
    End,
    FadeIn,
    FadeOut,
}

/// A clip's edge or fade handle being dragged.
#[derive(Debug, Clone, Copy)]
pub struct ClipEditDrag {
    pub clip_id: u64,
    pub part: ClipPart,
    /// The clip as the drag began.
    pub from: ClipShape,
    /// How far the pointer has moved since it was pressed, in samples.
    pub delta: i64,
    /// The edit last sent, if any yet.
    pub sent: Option<ClipEdit>,
    /// The clip's fade shape, sent along with fade edits.
    pub curve: opentone_runtime::CrossfadeCurve,
}

/// Where a clip sits and what it plays: what a trim or fade drag changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipShape {
    /// Timeline position of its element's start.
    pub element_start: u64,
    pub element_offset: u64,
    pub source_offset: u64,
    pub length: u64,
    pub source_length: u64,
    pub fade_in: u64,
    pub fade_out: u64,
}

impl ClipShape {
    pub fn of(clip: &ClipInfo, element_start: u64) -> Self {
        Self {
            element_start,
            element_offset: clip.element_offset_samples,
            source_offset: clip.source_offset_samples,
            length: clip.length_samples,
            source_length: clip.source_length_samples,
            fade_in: clip.fade_in_samples,
            fade_out: clip.fade_out_samples,
        }
    }
}

/// What a drag sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipEdit {
    Trim {
        element_offset: u64,
        source_offset: u64,
        length: u64,
    },
    Fades {
        fade_in: u64,
        fade_out: u64,
    },
}

/// The part of `clip` (drawn in `rect`) at `pos`, if any: a fade handle in the band along
/// its top, else an edge. On a narrow clip the grips narrow too, leaving its middle to move
/// it by.
pub fn part_at(rect: Rect, clip: &ClipInfo, samples_per_pixel: f32, pos: Pos) -> Option<ClipPart> {
    let grab = GRAB_PIXELS.min(rect.width() / 4.0);
    if !rect.expand(grab).contains(pos) {
        return None;
    }
    let near = |x: f32| (pos.x - x).abs() <= grab;
    if pos.y <= rect.top() + HANDLE_BAND {
        let (fade_in, fade_out) = fade_handles(rect, clip, samples_per_pixel);
        if near(fade_in) {
            return Some(ClipPart::FadeIn);
        }
        if near(fade_out) {
            return Some(ClipPart::FadeOut);
        }
    }
    if near(rect.left()) {
        Some(ClipPart::Start)
    } else if near(rect.right()) {
        Some(ClipPart::End)
    } else {
        None
    }
}

/// Horizontal positions of the fade-in and fade-out handles of `clip` drawn in `rect`.
pub fn fade_handles(rect: Rect, clip: &ClipInfo, samples_per_pixel: f32) -> (f32, f32) {
    let px = |samples: u64| samples as f32 / samples_per_pixel;
    (
        rect.left() + px(clip.fade_in_samples),
        rect.right() - px(clip.fade_out_samples),
    )
}

/// The edit a drag of `part` by `delta` samples makes to a clip shaped `from`. Trimmed
/// edges go through `snap` (a timeline position to the grid) and stay inside the audio
/// file and the element's start, the clip at least `min_length` long; fades stay inside
/// the clip.
pub fn edit_for(
    part: ClipPart,
    from: &ClipShape,
    delta: i64,
    min_length: u64,
    snap: impl Fn(i64) -> i64,
) -> ClipEdit {
    let left = (from.element_start + from.element_offset) as i64;
    let length = from.length as i64;
    let min_length = (min_length as i64).min(length);
    match part {
        ClipPart::Start => {
            let earliest = (left - from.source_offset as i64).max(from.element_start as i64);
            let latest = left + length - min_length;
            let moved = snap(left + delta).clamp(earliest.min(latest), latest) - left;
            ClipEdit::Trim {
                element_offset: (from.element_offset as i64 + moved) as u64,
                source_offset: (from.source_offset as i64 + moved) as u64,
                length: (length - moved) as u64,
            }
        }
        ClipPart::End => {
            let longest = from.source_length.saturating_sub(from.source_offset) as i64;
            let right = snap(left + length + delta)
                .clamp(left + min_length, left + longest.max(min_length));
            ClipEdit::Trim {
                element_offset: from.element_offset,
                source_offset: from.source_offset,
                length: (right - left) as u64,
            }
        }
        ClipPart::FadeIn => ClipEdit::Fades {
            fade_in: (from.fade_in as i64 + delta).clamp(0, length - from.fade_out as i64) as u64,
            fade_out: from.fade_out,
        },
        ClipPart::FadeOut => ClipEdit::Fades {
            fade_in: from.fade_in,
            fade_out: (from.fade_out as i64 - delta).clamp(0, length - from.fade_in as i64) as u64,
        },
    }
}

/// Shortest a trim leaves a clip, in seconds.
const MIN_CLIP_SECONDS: f64 = 0.01;

/// Start dragging `part` of `clip`, whose element starts at `element_start`.
pub fn begin(state: &mut DawState, clip: &ClipInfo, element_start: u64, part: ClipPart) {
    if state.interaction.loop_drag.is_some() {
        return;
    }
    state.interaction.clip_edit = Some(ClipEditDrag {
        clip_id: clip.id,
        part,
        from: ClipShape::of(clip, element_start),
        delta: 0,
        sent: None,
        curve: clip.fade_curve,
    });
}

/// Send the edit the drag has reached, if it changed. Every edit after the first joins the
/// first's undo step, so the whole drag undoes at once.
pub fn send(state: &mut DawState, engine: &mut AudioEngineHandle) {
    let snapper = state.snapper();
    let min_length = (MIN_CLIP_SECONDS * state.sample_rate as f64) as u64;
    let Some(drag) = &mut state.interaction.clip_edit else {
        return;
    };
    let snap = |pos: i64| snapper.snap(pos);
    let edit = edit_for(drag.part, &drag.from, drag.delta, min_length, snap);
    let unchanged = match edit {
        ClipEdit::Trim {
            element_offset,
            source_offset,
            length,
        } => {
            (element_offset, source_offset, length)
                == (
                    drag.from.element_offset,
                    drag.from.source_offset,
                    drag.from.length,
                )
        }
        ClipEdit::Fades { fade_in, fade_out } => {
            (fade_in, fade_out) == (drag.from.fade_in, drag.from.fade_out)
        }
    };
    if drag.sent == Some(edit) || (drag.sent.is_none() && unchanged) {
        return;
    }
    if drag.sent.is_some() {
        engine.continue_undo_step();
    }
    let (clip_id, curve) = (drag.clip_id, drag.curve);
    engine.send(match edit {
        ClipEdit::Trim {
            element_offset,
            source_offset,
            length,
        } => EngineMessage::SetClipTrim {
            clip_id,
            element_offset_samples: element_offset,
            source_offset_samples: source_offset,
            length_samples: length,
        },
        ClipEdit::Fades { fade_in, fade_out } => EngineMessage::SetClipFades {
            clip_id,
            fade_in_samples: fade_in,
            fade_out_samples: fade_out,
            curve,
        },
    });
    drag.sent = Some(edit);
}

/// Send the gain an Alt+drag has reached, if it changed. Every change after the first
/// joins the first's undo step, so the whole drag undoes at once.
pub fn send_gain_drag(state: &mut DawState, engine: &mut AudioEngineHandle) {
    let Some(drag) = &mut state.interaction.gain_drag else {
        return;
    };
    if drag.sent_db == Some(drag.db) || (drag.sent_db.is_none() && drag.db == drag.start_db) {
        return;
    }
    if drag.sent_db.is_some() {
        engine.continue_undo_step();
    }
    engine.send(EngineMessage::SetClipGain {
        clip_id: drag.clip_id,
        gain_db: drag.db,
    });
    drag.sent_db = Some(drag.db);
}

/// With `continues`, make the next edit part of the undo step before it (a drag's).
fn join(engine: &mut AudioEngineHandle, continues: bool) {
    if continues {
        engine.continue_undo_step();
    }
}

/// `seconds` at `rate` in samples, never below 0.
fn samples(seconds: f64, rate: u32) -> u64 {
    (seconds.max(0.0) * rate.max(1) as f64).round() as u64
}

/// Set a clip's gain in decibels (negative infinity for silence); with `continues`, as
/// part of a drag's undo step.
pub fn set_gain(engine: &mut AudioEngineHandle, clip_id: u64, gain_db: f32, continues: bool) {
    join(engine, continues);
    engine.send(EngineMessage::SetClipGain { clip_id, gain_db });
}

/// Play `length` seconds of `clip`'s file from `start` seconds into it, at `rate`; it
/// stays where it is in its element. The engine keeps the trim inside the file.
pub fn set_trim_seconds(
    engine: &mut AudioEngineHandle,
    clip: &ClipInfo,
    start: f64,
    length: f64,
    rate: u32,
    continues: bool,
) {
    join(engine, continues);
    engine.send(EngineMessage::SetClipTrim {
        clip_id: clip.id,
        element_offset_samples: clip.element_offset_samples,
        source_offset_samples: samples(start, rate),
        length_samples: samples(length, rate).max(1),
    });
}

/// Fade a clip in over its first `fade_in` seconds and out over its last `fade_out`, at
/// `rate`, along `curve`. The engine shortens fades that together overrun the clip.
pub fn set_fades_seconds(
    engine: &mut AudioEngineHandle,
    clip_id: u64,
    (fade_in, fade_out): (f64, f64),
    curve: opentone_runtime::CrossfadeCurve,
    rate: u32,
    continues: bool,
) {
    join(engine, continues);
    engine.send(EngineMessage::SetClipFades {
        clip_id,
        fade_in_samples: samples(fade_in, rate),
        fade_out_samples: samples(fade_out, rate),
        curve,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1000-sample clip 100 into an element at 1000, playing file frames 200 to 1200 of
    /// 2000, with fades of 100 and 200.
    fn shape() -> ClipShape {
        ClipShape {
            element_start: 1000,
            element_offset: 100,
            source_offset: 200,
            length: 1000,
            source_length: 2000,
            fade_in: 100,
            fade_out: 200,
        }
    }

    fn no_snap(pos: i64) -> i64 {
        pos
    }

    #[test]
    fn the_start_trims_within_the_file_and_the_element() {
        let edit = |delta| edit_for(ClipPart::Start, &shape(), delta, 10, no_snap);
        assert_eq!(
            edit(50),
            ClipEdit::Trim {
                element_offset: 150,
                source_offset: 250,
                length: 950
            }
        );
        // Back to the element's start (100 earlier), not the file's (200 earlier).
        assert_eq!(
            edit(-500),
            ClipEdit::Trim {
                element_offset: 0,
                source_offset: 100,
                length: 1100
            }
        );
        // Never shorter than the least length.
        assert_eq!(
            edit(5000),
            ClipEdit::Trim {
                element_offset: 1090,
                source_offset: 1190,
                length: 10
            }
        );
    }

    #[test]
    fn the_end_trims_within_the_file_and_snaps() {
        let edit = |delta| edit_for(ClipPart::End, &shape(), delta, 10, no_snap);
        let length = |edit| match edit {
            ClipEdit::Trim { length, .. } => length,
            _ => panic!(),
        };
        assert_eq!(length(edit(-300)), 700);
        assert_eq!(length(edit(5000)), 1800, "to the end of the file");
        assert_eq!(length(edit(-5000)), 10);
        // The new end (2100 + 37) snaps to the nearest 100.
        let snapped = edit_for(ClipPart::End, &shape(), 37, 10, |p| (p + 50) / 100 * 100);
        assert_eq!(length(snapped), 1000);
    }

    #[test]
    fn fades_stay_inside_the_clip() {
        let fades = |part, delta| edit_for(part, &shape(), delta, 10, no_snap);
        assert_eq!(
            fades(ClipPart::FadeIn, 400),
            ClipEdit::Fades {
                fade_in: 500,
                fade_out: 200
            }
        );
        assert_eq!(
            fades(ClipPart::FadeIn, 5000),
            ClipEdit::Fades {
                fade_in: 800,
                fade_out: 200
            }
        );
        assert_eq!(
            fades(ClipPart::FadeOut, 150),
            ClipEdit::Fades {
                fade_in: 100,
                fade_out: 50
            },
            "dragging the fade-out handle right shortens it"
        );
        assert_eq!(
            fades(ClipPart::FadeOut, -5000),
            ClipEdit::Fades {
                fade_in: 100,
                fade_out: 900
            }
        );
    }
}
