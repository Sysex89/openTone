//! Editor actions reached both from buttons and menus and from keyboard shortcuts.

use crate::utils::coordinates::snap_samples;
use crate::{AudioEngineHandle, ElementType, state::DawState};
use runtime::EngineMessage;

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

/// Delete the selected clip, or else the selected elements. The deletions are sent in one
/// frame, so they undo as one step.
pub fn delete_selection(state: &mut DawState, engine: &mut AudioEngineHandle) {
    if let Some(clip_id) = state.selection.selected_clip_id {
        engine.send(EngineMessage::DeleteClip(clip_id));
        state.selection.selected_clip_id = None;
        state.interaction.dragging_clip = None;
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
    state.interaction.dragging_element = None;
    state.interaction.resizing_element = None;
}

/// Copy each selected element, clips included, into its own layer (one undo step). The
/// copies go right after the selection, as laid out in it: each one moves by the span from
/// the earliest start to the latest end.
pub fn duplicate_selection(state: &DawState, engine: &mut AudioEngineHandle) {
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

/// Delete a track of the current cue with its elements, dropping any selection inside it.
pub fn delete_track(state: &mut DawState, engine: &mut AudioEngineHandle, layer_id: u64) {
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    forget_selection_in(state, layer_id);
    engine.send(EngineMessage::DeleteLayer {
        bank_id,
        cue_id,
        layer_id,
    });
}

/// Drop whatever selection points into a layer about to be deleted.
fn forget_selection_in(state: &mut DawState, layer_id: u64) {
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
    let snapped = snap_samples(time as i64, state.snap_interval_samples, state.snap_enabled) as u64;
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

/// Move the playhead to `time`.
pub fn move_playhead(state: &mut DawState, engine: &mut AudioEngineHandle, time: u64) {
    state.playhead_position = time;
    engine.send(EngineMessage::Seek(time));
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
    let time = snap_samples(time as i64, state.snap_interval_samples, state.snap_enabled) as u64;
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
    engine.send(EngineMessage::SetLoopRange {
        start: state.loop_start,
        end: state.loop_end,
    });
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
        for asset in &mut state.imported_assets {
            if asset == from {
                *asset = to.clone();
            }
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
pub fn locate_missing(state: &mut DawState, engine: &mut AudioEngineHandle, from: &str) {
    let path = std::path::Path::new(from);
    let mut dialog = rfd::FileDialog::new()
        .set_title(format!("Locate {}", path.display()))
        .add_filter("WAV audio", &["wav", "WAV"]);
    if let Some(name) = path.file_name() {
        dialog = dialog.set_file_name(name.to_string_lossy());
    }
    if let Some(found) = dialog.pick_file() {
        relink(state, engine, from, &found);
    }
}
