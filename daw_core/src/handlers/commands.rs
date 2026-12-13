//! Editor actions reached both from buttons and menus and from keyboard shortcuts.

use crate::{AudioEngineHandle, ElementType, state::DawState};
use opentone_runtime::{BankId, CueId, EngineMessage};

/// Undo the last edit (`back`) or redo the last undone one. A clip brought back keeps its
/// file in Assets, even if the file was removed from the list meanwhile.
pub fn step_history(state: &mut DawState, engine: &mut AudioEngineHandle, back: bool) {
    // A drag under way ends: the undo takes back what it did, and a step after it would
    // join the step now last in the history, an edit of something else.
    state.cancel_interactions();
    // So do drops waiting for the track or element they asked for: an undo may have taken
    // it back, and they would take the next one made instead.
    state.pending_drops.clear();
    engine.send(if back {
        EngineMessage::Undo
    } else {
        EngineMessage::Redo
    });
    crate::handlers::assets::relist_used_assets(state, engine.session());
}

/// Start playback, or pause it if it is running.
pub fn toggle_play(engine: &mut AudioEngineHandle) {
    engine.send(if engine.is_playing() {
        EngineMessage::Pause
    } else {
        EngineMessage::Play
    });
}

/// Move the playhead to the start of the timeline without changing whether it plays.
pub fn return_to_start(state: &mut DawState, engine: &mut AudioEngineHandle) {
    state.playhead_position = 0;
    engine.send(EngineMessage::Seek(0));
}

/// The selected elements: the primary selection and any multi-selected with it, in ID order.
/// Empty while no element is the primary selection.
pub fn selected_elements(state: &DawState) -> Vec<u64> {
    let Some(primary) = state.selection.selected_element_id else {
        return Vec::new();
    };
    let mut ids: Vec<u64> = state
        .selection
        .selected_element_ids
        .iter()
        .copied()
        .collect();
    ids.push(primary);
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// An element copied with its clips (which share its audio), placed relative to the others
/// copied with it: tracks below the topmost, and time after the earliest.
#[derive(Debug, Clone)]
pub struct CopiedElement {
    pub track_offset: usize,
    pub start_offset: u64,
    pub element: opentone_runtime::Element,
    /// Where it was copied from, for a linked paste: (bank, cue, element). `None` once the
    /// project it was copied from is closed: its IDs could name anything in another.
    pub source: Option<(BankId, CueId, u64)>,
}

/// Copy the selected elements of the current cue. Returns a line for the system clipboard
/// (so the next paste shortcut reaches the editor), or none if nothing was selected.
pub fn copy_selection(state: &mut DawState, engine: &AudioEngineHandle) -> Option<String> {
    let (bank_id, cue_id) = (state.current_bank_id?, state.current_cue_id?);
    let selected = selected_elements(state);
    let cue = engine.session().get_bank(bank_id)?.get_cue(cue_id)?;
    let found: Vec<(usize, &opentone_runtime::Element)> = cue
        .layers
        .iter()
        .enumerate()
        .flat_map(|(track, layer)| layer.elements.iter().map(move |e| (track, e)))
        .filter(|(_, e)| selected.contains(&e.id))
        .collect();
    let top = found.iter().map(|(track, _)| *track).min()?;
    let first = found.iter().map(|(_, e)| e.start_time_samples).min()?;
    state.clipboard = found
        .iter()
        .map(|(track, e)| CopiedElement {
            track_offset: track - top,
            start_offset: e.start_time_samples - first,
            element: (*e).clone(),
            source: Some((bank_id, cue_id, e.id)),
        })
        .collect();
    let names: Vec<&str> = found.iter().map(|(_, e)| e.name.as_str()).collect();
    state.status_message = Some(format!("Copied {} element(s)", names.len()));
    Some(format!(
        "openTone: {} element(s): {}",
        names.len(),
        names.join(", ")
    ))
}

/// Copy the selected elements, then delete them (one undo step).
pub fn cut_selection(state: &mut DawState, engine: &mut AudioEngineHandle) -> Option<String> {
    let line = copy_selection(state, engine)?;
    state.selection.selected_clip_id = None;
    delete_selection(state, engine);
    state.status_message = Some(format!("Cut {} element(s)", state.clipboard.len()));
    Some(line)
}

/// Where a paste of `copied` (track offset, start offset, length) goes on tracks from
/// `first_track` on, as early as `time` allows: the earliest start at which none of the
/// pasted elements overlaps an element already on its track. `tracks` holds each track's
/// element spans (start, end); tracks past its end are empty.
pub fn paste_position(
    tracks: &[Vec<(u64, u64)>],
    copied: &[(usize, u64, u64)],
    first_track: usize,
    time: u64,
) -> u64 {
    let mut at = time;
    loop {
        // The furthest any element in the way pushes the paste.
        let pushed = copied
            .iter()
            .filter_map(|&(track_offset, start_offset, length)| {
                let spans = tracks.get(first_track + track_offset)?;
                let (start, end) = (at + start_offset, at + start_offset + length.max(1));
                spans
                    .iter()
                    .filter(|&&(s, e)| s < end && start < e)
                    .map(|&(_, e)| e - start_offset)
                    .max()
            })
            .max();
        match pushed {
            Some(later) if later > at => at = later,
            _ => return at,
        }
    }
}

/// Paste the copied elements into the current cue, the topmost on track `track` (or the
/// selected element's track, or the first) and the earliest at `time`, or later if
/// elements already there are in the way. The pasted elements become the selection; if
/// `linked`, they are links of the elements they were copied from (see `Element::link`).
pub fn paste(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    track: Option<usize>,
    time: u64,
    linked: bool,
) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    if state.clipboard.is_empty() {
        state.status_message = Some("Nothing to paste: copy elements first".into());
        return;
    }
    let Some(cue) = engine
        .session()
        .get_bank(bank_id)
        .and_then(|b| b.get_cue(cue_id))
    else {
        return;
    };
    let first_track = track
        .or_else(|| {
            let selected = selected_elements(state);
            cue.layers
                .iter()
                .position(|l| l.elements.iter().any(|e| selected.contains(&e.id)))
        })
        .unwrap_or(0);
    let tracks: Vec<Vec<(u64, u64)>> = cue
        .layers
        .iter()
        .map(|l| {
            l.elements
                .iter()
                .map(|e| (e.start_time_samples, e.end_samples()))
                .collect()
        })
        .collect();
    let copied: Vec<(usize, u64, u64)> = state
        .clipboard
        .iter()
        .map(|c| (c.track_offset, c.start_offset, c.element.duration_samples))
        .collect();
    let at = paste_position(&tracks, &copied, first_track, time);
    let before: std::collections::HashSet<u64> = cue
        .layers
        .iter()
        .flat_map(|l| l.elements.iter().map(|e| e.id))
        .collect();
    let elements = state
        .clipboard
        .iter()
        .map(|c| opentone_runtime::PastedElement {
            track: first_track + c.track_offset,
            start_time_samples: at + c.start_offset,
            element: c.element.clone(),
            link_to: c.source.filter(|_| linked),
        })
        .collect();
    engine.send(EngineMessage::PasteElements {
        bank_id,
        cue_id,
        elements,
    });

    // Select what was pasted, and list its audio in Assets (it may come from another project).
    let Some(cue) = engine
        .session()
        .get_bank(bank_id)
        .and_then(|b| b.get_cue(cue_id))
    else {
        return;
    };
    let mut pasted: Vec<u64> = cue
        .layers
        .iter()
        .flat_map(|l| l.elements.iter().map(|e| e.id))
        .filter(|id| !before.contains(id))
        .collect();
    pasted.sort_unstable();
    state.clear_selection();
    if let Some(&first) = pasted.first() {
        state.select_element(first);
        state.selection.selected_element_ids = pasted.iter().copied().collect();
    }
    for clip in state.clipboard.iter().flat_map(|c| c.element.clips.iter()) {
        if !state.imported_assets.contains(&clip.asset_id) {
            state.imported_assets.push(clip.asset_id.clone());
        }
    }
    let moved = if at == time {
        ""
    } else {
        " (moved later to fit)"
    };
    let unlinked = if linked && state.clipboard.iter().any(|c| c.source.is_none()) {
        ", unlinked: copied from another project"
    } else {
        ""
    };
    state.status_message = Some(format!(
        "Pasted {} element(s) at {}{moved}{unlinked}",
        pasted.len(),
        crate::utils::time_format::format_time(at, state.sample_rate)
    ));
}

/// Delete the selected clip, or else the selected elements. The deletions are sent in one
/// frame, so they undo as one step. A drag or menu open ends with them, as it would hold on
/// to what is deleted.
pub fn delete_selection(state: &mut DawState, engine: &mut AudioEngineHandle) {
    if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
        if let Some(marker_id) = state.selection.selected_marker_id.take() {
            state.cancel_interactions();
            engine.send(EngineMessage::DeleteMarker {
                bank_id,
                cue_id,
                marker_id,
            });
            return;
        }
        if let Some(jump_id) = state.selection.selected_jump_id.take() {
            state.cancel_interactions();
            engine.send(EngineMessage::DeleteJump {
                bank_id,
                cue_id,
                jump_id,
            });
            return;
        }
        if let Some(tempo_id) = state.selection.selected_tempo_id.take() {
            state.cancel_interactions();
            engine.send(EngineMessage::DeleteTempoMarker {
                bank_id,
                cue_id,
                tempo_id,
            });
            return;
        }
    }
    if state.current_cue_id.is_some()
        && let Some(clip_id) = state.selection.selected_clip_id
    {
        engine.send(EngineMessage::DeleteClip(clip_id));
        state.selection.selected_clip_id = None;
        state.cancel_interactions();
        return;
    }
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let elements = selected_elements(state);
    if elements.is_empty() {
        return;
    }
    for element_id in elements {
        engine.send(EngineMessage::DeleteElementInCue {
            bank_id,
            cue_id,
            element_id,
        });
    }
    state.selection.selected_element_id = None;
    state.selection.selected_element_ids.clear();
    state.cancel_interactions();
}

/// Copy each selected element, clips included, into its own layer (one undo step). The
/// copies go right after the selection, as laid out in it: each one moves by the span from
/// the earliest start to the latest end.
/// If `linked`, the copies are links of their originals.
pub fn duplicate_selection(state: &DawState, engine: &mut AudioEngineHandle, linked: bool) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let selected = selected_elements(state);
    let spans: Vec<(u64, u64)> = state
        .current_cue()
        .into_iter()
        .flat_map(|cue| cue.layers.iter())
        .flat_map(|layer| layer.elements.iter())
        .filter(|e| selected.contains(&e.id))
        .map(|e| {
            let start = e.start_time_samples;
            (start, start.saturating_add(e.duration_samples))
        })
        .collect();
    let first = spans.iter().map(|s| s.0).min().unwrap_or(0);
    let last = spans.iter().map(|s| s.1).max().unwrap_or(0);
    for element_id in selected {
        engine.send(EngineMessage::DuplicateElementInCue {
            bank_id,
            cue_id,
            element_id,
            offset_samples: Some(last.saturating_sub(first)),
            linked,
        });
    }
}

/// Move a track to position `new_index` in the current cue.
pub fn move_track(
    state: &DawState,
    engine: &mut AudioEngineHandle,
    layer_id: u64,
    new_index: usize,
) {
    if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
        engine.send(EngineMessage::MoveLayer {
            bank_id,
            cue_id,
            layer_id,
            new_index,
        });
    }
}

/// Delete a track of the current cue with its elements, dropping any selection inside it
/// and ending any drag (which may hold one of its elements).
pub fn delete_track(state: &mut DawState, engine: &mut AudioEngineHandle, layer_id: u64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    forget_selection_in(state, layer_id);
    state.cancel_interactions();
    engine.send(EngineMessage::DeleteLayer {
        bank_id,
        cue_id,
        layer_id,
    });
}

/// Drop whatever selection points into a layer about to be deleted.
fn forget_selection_in(state: &mut DawState, layer_id: u64) {
    if state.selection.selected_layer_id == Some(layer_id) {
        state.selection.selected_layer_id = None;
    }
    let Some(layer) = state
        .current_cue()
        .and_then(|c| c.layers.iter().find(|l| l.id == layer_id))
    else {
        return;
    };
    let element_ids: Vec<u64> = layer.elements.iter().map(|e| e.id).collect();
    let clip_ids: Vec<u64> = layer
        .elements
        .iter()
        .flat_map(|e| e.clips.iter().map(|c| c.id))
        .collect();
    let selection = &mut state.selection;
    if selection
        .selected_clip_id
        .is_some_and(|id| clip_ids.contains(&id))
    {
        selection.selected_clip_id = None;
    }
    for element_id in element_ids {
        if selection.selected_element_id == Some(element_id) {
            selection.selected_element_id = None;
        }
        selection.selected_element_ids.remove(&element_id);
    }
    // Keep a multi-selection consistent: its primary must be one of its members.
    if selection.selected_element_id.is_none() {
        selection.selected_element_id = selection.selected_element_ids.iter().next().copied();
    }
}

/// Add an empty element to a track at `time`, snapped to the grid unless that would put it
/// inside an element. It lasts a second, or less if the next element starts sooner.
pub fn add_empty_element(
    state: &DawState,
    engine: &mut AudioEngineHandle,
    layer_id: u64,
    time: u64,
) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let Some(layer) = state
        .current_cue()
        .and_then(|c| c.layers.iter().find(|l| l.id == layer_id))
    else {
        return;
    };
    let inside = |t: u64| {
        layer
            .elements
            .iter()
            .any(|e| (e.start_time_samples..e.start_time_samples + e.duration_samples).contains(&t))
    };
    let snapped = state.snapper().snap(time as i64) as u64;
    let start = if inside(snapped) { time } else { snapped };
    let one_second = state.sample_rate as u64;
    let next_start = layer
        .elements
        .iter()
        .map(|e| e.start_time_samples)
        .filter(|&s| s > start)
        .min();
    let duration = next_start.map_or(one_second, |next| (next - start).min(one_second));
    engine.send(EngineMessage::AddElementToCue {
        bank_id,
        cue_id,
        layer_id,
        element_type: ElementType::Sequential,
        name: format!("Element {}", layer.elements.len() + 1),
        start_time_samples: start,
        duration_samples: duration.max(1),
    });
}

/// Add an empty track at the bottom of the cue on show.
pub fn add_track(state: &DawState, engine: &mut AudioEngineHandle) {
    if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
        engine.send(EngineMessage::AddLayerToCue { bank_id, cue_id });
    }
}

pub fn stop(engine: &mut AudioEngineHandle) {
    engine.send(EngineMessage::Stop);
}

/// Start a new pass of every element now, as if the loop had wrapped.
pub fn next_pass(engine: &mut AudioEngineHandle) {
    engine.send(EngineMessage::NextPass);
}

/// Move the playhead to `time`.
pub fn move_playhead(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    state.playhead_position = time;
    engine.send(EngineMessage::Seek(time));
}

/// Loop from `a` to `b` (in either order, snapped to the grid), turning the loop on.
pub fn set_loop_range(state: &mut DawState, engine: &mut AudioEngineHandle, a: u64, b: u64) {
    let snap = |t: u64| state.snapper().snap(t as i64) as u64;
    let (start, end) = (snap(a.min(b)), snap(a.max(b)));
    apply_loop(state, engine, start, end);
}

/// Loop over the selected elements, exactly: from the earliest start to the latest end.
pub fn loop_selection(state: &mut DawState, engine: &mut AudioEngineHandle) {
    let selected = selected_elements(state);
    let spans: Vec<(u64, u64)> = state
        .current_cue()
        .into_iter()
        .flat_map(|cue| cue.layers.iter())
        .flat_map(|layer| layer.elements.iter())
        .filter(|e| selected.contains(&e.id))
        .map(|e| {
            (
                e.start_time_samples,
                e.start_time_samples + e.duration_samples,
            )
        })
        .collect();
    let (Some(start), Some(end)) = (
        spans.iter().map(|s| s.0).min(),
        spans.iter().map(|s| s.1).max(),
    ) else {
        return;
    };
    apply_loop(state, engine, start, end);
}

/// Loop from `start` to `end` (see [`send_loop_range`]), turning the loop on.
fn apply_loop(state: &mut DawState, engine: &mut AudioEngineHandle, start: u64, end: u64) {
    state.loop_start = start;
    state.loop_end = end;
    if !state.loop_enabled {
        state.loop_enabled = true;
        engine.send(EngineMessage::SetLoopEnabled { enabled: true });
    }
    send_loop_range(state, engine);
}

/// Send the loop range `state` holds, its end moved to at least 10 ms after its start first,
/// as the engine keeps it, so the editor shows the loop that plays.
pub fn send_loop_range(state: &mut DawState, engine: &mut AudioEngineHandle) {
    state.loop_end = state.loop_end.max(state.loop_start + min_loop(state));
    engine.send(EngineMessage::SetLoopRange {
        start: state.loop_start,
        end: state.loop_end,
    });
}

/// Turn the loop on or off. Turned on with no range yet, it loops four seconds from where
/// its start is.
pub fn toggle_loop(state: &mut DawState, engine: &mut AudioEngineHandle) {
    state.loop_enabled = !state.loop_enabled;
    if state.loop_enabled && state.loop_end <= state.loop_start {
        state.loop_end = state.loop_start + 4 * state.sample_rate as u64;
    }
    engine.send(EngineMessage::SetLoopEnabled {
        enabled: state.loop_enabled,
    });
    send_loop_range(state, engine);
}

/// Which end of the loop range to set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopEnd {
    Start,
    End,
}

/// Put one end of the loop at `time` (snapped) and turn the loop on. If the other end is on
/// the wrong side, it moves to make a four-second loop.
pub fn set_loop_end(state: &mut DawState, engine: &mut AudioEngineHandle, end: LoopEnd, time: u64) {
    let time = state.snapper().snap(time as i64) as u64;
    let four_seconds = 4 * state.sample_rate as u64;
    match end {
        LoopEnd::Start => {
            state.loop_start = time;
            if state.loop_end <= time {
                state.loop_end = time + four_seconds;
            }
        }
        LoopEnd::End => {
            state.loop_end = time;
            if state.loop_start >= time {
                state.loop_start = time.saturating_sub(four_seconds);
            }
        }
    }
    state.loop_enabled = true;
    engine.send(EngineMessage::SetLoopEnabled { enabled: true });
    send_loop_range(state, engine);
}

/// The shortest loop, as the engine keeps it: 10 ms.
fn min_loop(state: &DawState) -> u64 {
    (state.sample_rate as u64 / 100).max(1)
}

/// One end of the loop being dragged on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopDrag {
    pub end: LoopEnd,
    /// Where that end was when the drag began.
    pub from: u64,
    /// Whether the drag has sent an edit yet: later ones join its undo step.
    pub sent: bool,
}

/// Take hold of one end of the loop.
pub fn begin_loop_drag(state: &mut DawState, end: LoopEnd) {
    let from = match end {
        LoopEnd::Start => state.loop_start,
        LoopEnd::End => state.loop_end,
    };
    state.interaction.loop_drag = Some(LoopDrag {
        end,
        from,
        sent: false,
    });
}

/// Move the end being dragged to `delta` samples from where it was taken, snapped, and
/// never nearer the other end than the shortest loop. The whole drag is one undo step.
pub fn drag_loop(state: &mut DawState, engine: &mut AudioEngineHandle, delta: i64) {
    let Some(drag) = state.interaction.loop_drag else {
        return;
    };
    let to = state.snapper().snap(drag.from as i64 + delta) as u64;
    let min = min_loop(state);
    let (start, end) = match drag.end {
        LoopEnd::Start => (to.min(state.loop_end.saturating_sub(min)), state.loop_end),
        LoopEnd::End => (state.loop_start, to.max(state.loop_start + min)),
    };
    if (start, end) == (state.loop_start, state.loop_end) {
        return;
    }
    (state.loop_start, state.loop_end) = (start, end);
    if drag.sent {
        engine.continue_undo_step();
    }
    send_loop_range(state, engine);
    state.interaction.loop_drag = Some(LoopDrag { sent: true, ..drag });
}

/// A new loop being drawn on the ruler, from where the drag began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopDraw {
    /// The time the drag began at, one end of the new loop.
    pub anchor: u64,
    /// Whether the drag has sent an edit yet: later ones join its undo step.
    pub sent: bool,
}

/// Start drawing a new loop from `anchor`.
pub fn begin_loop_draw(state: &mut DawState, anchor: u64) {
    state.interaction.loop_draw = Some(LoopDraw {
        anchor,
        sent: false,
    });
}

/// Loop from where the drawing began to `to`, in either order and snapped, turning the
/// loop on. The whole drag, the switch with it, is one undo step.
pub fn draw_loop(state: &mut DawState, engine: &mut AudioEngineHandle, to: u64) {
    let Some(draw) = state.interaction.loop_draw else {
        return;
    };
    let snap = |t: u64| state.snapper().snap(t as i64) as u64;
    let snapped = (snap(draw.anchor.min(to)), snap(draw.anchor.max(to)));
    let unchanged = snapped == (state.loop_start, state.loop_end) && state.loop_enabled;
    if to == draw.anchor || unchanged {
        return;
    }
    if draw.sent {
        engine.continue_undo_step();
    }
    set_loop_range(state, engine, draw.anchor, to);
    state.interaction.loop_draw = Some(LoopDraw { sent: true, ..draw });
}

/// Move whichever end of the loop is nearer `time` to it, snapped (Alt+click on the ruler).
pub fn move_nearer_loop_end(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    let to = state.snapper().snap(time as i64) as u64;
    let min = min_loop(state);
    if time.abs_diff(state.loop_start) <= time.abs_diff(state.loop_end) {
        state.loop_start = to.min(state.loop_end.saturating_sub(min));
    } else {
        state.loop_end = to.max(state.loop_start + min);
    }
    send_loop_range(state, engine);
}

/// Put one end of the loop at `seconds`, as typed (not snapped); with `continues`, as part
/// of a drag's undo step. An end that would come at or before the start goes half a second
/// after it.
pub fn set_loop_end_seconds(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    end: LoopEnd,
    seconds: f64,
    continues: bool,
) {
    if continues {
        engine.continue_undo_step();
    }
    let rate = state.sample_rate as u64;
    let time = (seconds.max(0.0) * rate as f64).round() as u64;
    match end {
        LoopEnd::Start => state.loop_start = time,
        LoopEnd::End => state.loop_end = time,
    }
    if state.loop_end <= state.loop_start {
        state.loop_end = state.loop_start + rate / 2;
    }
    send_loop_range(state, engine);
}

/// Whether clips of this audio file are missing their file.
pub fn is_missing(state: &DawState, asset_id: &str) -> bool {
    state
        .session
        .as_ref()
        .is_some_and(|s| s.missing_files.iter().any(|m| m == asset_id))
}

/// Point the clips of missing file `from` at `to`, then look beside `to` for the other
/// missing files (by file name) and relink those found too, all as one undo step. Updates
/// the asset list and reports in the status bar.
pub fn relink(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    from: &str,
    to: &std::path::Path,
) {
    let mut pairs = vec![(from.to_string(), to.to_path_buf())];
    if let (Some(dir), Some(session)) = (to.parent(), &state.session) {
        for other in session.missing_files.iter().filter(|m| m.as_str() != from) {
            if let Some(name) = std::path::Path::new(other).file_name()
                && dir.join(name).is_file()
            {
                pairs.push((other.clone(), dir.join(name)));
            }
        }
    }
    for (from, to) in &pairs {
        let to = to.to_string_lossy().into_owned();
        if state.imported_assets.contains(&to) {
            // Relinked to a file already listed: listed once, and the old file listed
            // again (at the end) if undo brings its clips back.
            state.imported_assets.retain(|a| a != from);
            if !state.removed_assets.contains(from) {
                state.removed_assets.push(from.clone());
            }
        } else {
            for asset in &mut state.imported_assets {
                if asset == from {
                    *asset = to.clone();
                }
            }
            state.relinked_assets.push((from.clone(), to.clone()));
        }
        engine.send(EngineMessage::RelinkAudio {
            from: from.clone(),
            to,
        });
    }
    state.status_message = Some(match pairs.len() {
        1 => format!("Relinked {}", to.display()),
        n => format!(
            "Relinked {n} files from {}",
            to.parent().unwrap_or(to).display()
        ),
    });
}

/// Ask where missing file `from` is now, and relink it (and others found beside it).
pub fn locate_missing(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    dialogs: &dyn crate::dialogs::FileDialogs,
    from: &str,
) {
    let path = std::path::Path::new(from);
    let mut request = crate::dialogs::FileRequest::new(
        "Audio files (WAV, Ogg)",
        opentone_runtime::assets::SUPPORTED_AUDIO_EXTENSIONS,
    )
    .title(format!("Locate {}", path.display()));
    if let Some(name) = path.file_name() {
        request = request.file_name(name.to_string_lossy());
    }
    if let Some(found) = dialogs.pick_file(&request) {
        relink(state, engine, from, &found);
    }
}

/// Add a marker at `time` (snapped to the grid), named after the markers already there, and
/// select it once the engine has it.
pub fn add_marker(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    // Exits, pickups and games find markers by name: not one taken.
    let name = state.current_cue().map_or_else(
        || "Marker 1".to_string(),
        |c| super::banks::free_name("Marker", c.markers.iter().map(|m| m.name.as_str())),
    );
    let position = state.snapper().snap(time as i64);
    engine.send(EngineMessage::AddMarker {
        bank_id,
        cue_id,
        name,
        position: position as u64,
    });
    state.selection.select_new_mark = Some(crate::handlers::mark_drag::MarkKind::Marker);
}

/// Add a tempo marker at `time` (snapped), with the tempo and metre in force there (120
/// BPM in 4/4 before any). It is selected once the engine has it.
pub fn add_tempo_marker(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let position = state.snapper().snap(time as i64) as u64;
    let before = state.current_cue().and_then(|c| {
        c.tempo
            .iter()
            .filter(|t| t.position <= position)
            .max_by_key(|t| t.position)
            .cloned()
    });
    let (bpm, beats_per_bar, beat_unit) =
        before.map_or((120.0, 4, 4), |t| (t.bpm, t.beats_per_bar, t.beat_unit));
    engine.send(EngineMessage::AddTempoMarker {
        bank_id,
        cue_id,
        position,
        bpm,
        beats_per_bar,
        beat_unit,
    });
    state.selection.select_new_mark = Some(crate::handlers::mark_drag::MarkKind::Tempo);
}

/// Length of a new jump region outside the loop range, in seconds.
const NEW_JUMP_SECONDS: u64 = 2;

/// Add a jump region at `time`: the loop range if `time` is inside it, else two seconds from
/// `time` (snapped to the grid). It is selected once the engine has it.
pub fn add_jump(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let in_loop = state.loop_enabled && state.loop_start <= time && time < state.loop_end;
    let (start, end) = if in_loop {
        (state.loop_start, state.loop_end)
    } else {
        let start = state.snapper().snap(time as i64) as u64;
        (start, start + NEW_JUMP_SECONDS * state.sample_rate as u64)
    };
    engine.send(EngineMessage::AddJump {
        bank_id,
        cue_id,
        start,
        end,
    });
    state.selection.select_new_mark = Some(crate::handlers::mark_drag::MarkKind::Jump);
}

/// Snap the selected elements' starts, and their clips' offsets (or the selected clip's), to
/// the grid.
pub fn quantize_selection(state: &mut DawState, engine: &mut AudioEngineHandle) {
    let snapper = state.snapper();
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let selected = selected_elements(state);
    let Some(cue) = state.current_cue() else {
        return;
    };
    let snap = |t: u64| snapper.snap_always(t as i64) as u64;
    for layer in &cue.layers {
        for element in &layer.elements {
            let element_selected = selected.contains(&element.id);
            let mut start = element.start_time_samples;
            if element_selected {
                start = snap(element.start_time_samples);
                if start != element.start_time_samples {
                    engine.send(EngineMessage::MoveElementInCue {
                        bank_id,
                        cue_id,
                        element_id: element.id,
                        new_layer_id: layer.id,
                        new_start_time_samples: start,
                        new_duration_samples: element.duration_samples,
                    });
                }
            }
            for clip in &element.clips {
                if element_selected || state.selection.selected_clip_id == Some(clip.id) {
                    // Offsets are relative to the element: snap the clip's place on the
                    // timeline, then measure it from the element's (possibly snapped) start.
                    let at = element.start_time_samples + clip.element_offset_samples;
                    let offset = snap(at).saturating_sub(start);
                    if offset != clip.element_offset_samples {
                        engine.send(EngineMessage::MoveClip {
                            clip_id: clip.id,
                            new_element_offset_samples: offset,
                            new_element_id: element.id,
                        });
                    }
                }
            }
        }
    }
}

/// Make every selected element (as Delete sees the selection) of type `element_type`.
pub fn set_selection_type(
    state: &DawState,
    engine: &mut AudioEngineHandle,
    element_type: opentone_runtime::ElementType,
) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    for element_id in selected_elements(state) {
        engine.send(EngineMessage::SetElementTypeInCue {
            bank_id,
            cue_id,
            element_id,
            element_type,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::paste_position;

    #[test]
    fn a_paste_moves_later_until_no_element_is_in_the_way() {
        // Track 0 has an element at 0..100, track 1 one at 150..200.
        let tracks = vec![vec![(0, 100)], vec![(150, 200)]];
        // A at 0 for 50 on the first track, B 20 later for 50 on the next.
        let copied = [(0, 0, 50), (1, 20, 50)];
        // At 0, A hits 0..100, so 100; there B (120..170) hits 150..200, so 180.
        assert_eq!(paste_position(&tracks, &copied, 0, 0), 180);
        assert_eq!(
            paste_position(&tracks, &copied, 0, 300),
            300,
            "nothing in the way"
        );
        // Onto track 1 and past the last track: only 150..200 can be in the way.
        assert_eq!(paste_position(&tracks, &copied, 1, 120), 200);
        // Touching ends are not in the way.
        assert_eq!(paste_position(&tracks, &[(0, 0, 50)], 0, 100), 100);
    }

    #[test]
    fn relinking_onto_a_listed_file_lists_it_once() {
        let (mut engine, _audio) = opentone_runtime::create_engine(48_000, 2);
        let mut state = crate::state::DawState::new(48_000);
        state.imported_assets = vec!["/old/a.wav".into(), "/new/a.wav".into()];
        super::relink(
            &mut state,
            &mut engine,
            "/old/a.wav",
            std::path::Path::new("/new/a.wav"),
        );
        assert_eq!(state.imported_assets, ["/new/a.wav"]);
    }
}
