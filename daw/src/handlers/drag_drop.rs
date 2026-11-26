use crate::handlers::engine_events::send_add_element;
use crate::utils::coordinates::{
    ElementEdge, find_element_at_position, pixels_to_samples, snap_samples, track_top_y,
    y_to_track_index,
};
use crate::{
    AudioEngineHandle,
    state::{
        ClipDragState, DawState, ElementDragState, ElementResizeState, PendingDrop,
        PendingDropStage,
    },
};
use eframe::egui;
use runtime::EngineMessage;
use std::path::Path;

/// Length of a WAV file in samples at `target_sample_rate`, read from its header.
fn probe_wav_duration_samples(path: &str, target_sample_rate: u32) -> Option<u64> {
    let info = runtime::assets::probe_wav(Path::new(path)).ok()?;
    let seconds = info.frames as f64 / info.sample_rate.max(1) as f64;
    Some((seconds * target_sample_rate as f64).round() as u64)
}

/// Place audio files dropped from the file manager at `pos` (window points), if that is on a
/// track of the current cue: dropped inside an element they become its clips, where it was
/// dropped; elsewhere each becomes an element sized to its audio, one after another from
/// the drop time (later where elements are in the way). One undo step. Returns a line for
/// the status bar, or `None` if `pos` is not on a track.
///
/// The clips are added at once, in the order given, with no audio yet (their lengths come
/// from the files' headers); the bank then reads it in the background, as when it is
/// loaded. So the clips keep their order, whichever file is read first.
pub fn place_dropped_files(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    pos: egui::Pos2,
    files: &[String],
) -> Option<String> {
    let (bank_id, cue_id) = (state.current_bank_id?, state.current_cue_id?);
    let lanes = state.viewport.timeline_rect;
    let (ruler, track_height) = (state.config.ruler_height, state.config.track_height);
    if files.is_empty() || !lanes.contains(pos) || pos.y < lanes.top() + ruler {
        return None;
    }
    let track = y_to_track_index(pos.y, lanes, ruler, track_height);
    let raw = state.viewport.view_offset_samples
        + pixels_to_samples(pos.x - lanes.min.x, state.viewport.zoom, state.sample_rate);
    let time = snap_samples(raw, state.snap_interval_samples, state.snap_enabled).max(0) as u64;
    let layer = engine
        .session()
        .get_bank(bank_id)?
        .get_cue(cue_id)?
        .layers
        .get(track)?;
    let (layer_id, layer_name) = (layer.id, layer.name.clone());
    let at = crate::utils::time_format::format_time(time, state.sample_rate);

    let length_of = |file: &str| {
        probe_wav_duration_samples(file, state.sample_rate)
            .unwrap_or(state.sample_rate as u64)
            .max(1)
    };
    let add_clip = |engine: &mut AudioEngineHandle, element_id: u64, file: &str, offset: u64| {
        let name = Path::new(file)
            .file_name()
            .map_or(file.to_string(), |n| n.to_string_lossy().into_owned());
        engine.send(EngineMessage::AddClip {
            bank_id,
            cue_id,
            element_id,
            clip: runtime::Clip::missing(file, name, offset, length_of(file)),
        });
    };
    // Into the element dropped on: all the files, as clips where they were dropped.
    if let Some(element) = layer.elements.iter().find(|e| e.contains(time)) {
        let (element_id, offset, name) = (
            element.id,
            time - element.start_time_samples,
            element.name.clone(),
        );
        for file in files {
            add_clip(engine, element_id, file, offset);
        }
        engine.send(EngineMessage::LoadBank(bank_id));
        return Some(format!("{} clip(s) added to {name}", files.len()));
    }

    // Onto empty space: an element per file, one after another.
    let mut spans: Vec<(u64, u64)> = layer
        .elements
        .iter()
        .map(|e| (e.start_time_samples, e.end_samples()))
        .collect();
    let mut cursor = time;
    for file in files {
        let length = length_of(file);
        let start = crate::handlers::commands::paste_position(
            std::slice::from_ref(&spans),
            &[(0, 0, length)],
            0,
            cursor,
        );
        let before: std::collections::HashSet<u64> = element_ids(engine, bank_id, cue_id, layer_id);
        let file_name = Path::new(file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Element");
        engine.send(EngineMessage::AddElementToCue {
            bank_id,
            cue_id,
            layer_id,
            element_type: runtime::ElementType::Sequential,
            name: format!("{file_name} Element"),
            start_time_samples: start,
            duration_samples: length,
        });
        // The engine applies edits at once: the new element is the one not there before.
        let added = element_ids(engine, bank_id, cue_id, layer_id)
            .into_iter()
            .find(|id| !before.contains(id))?;
        add_clip(engine, added, file, 0);
        spans.push((start, start + length));
        cursor = start + length;
    }
    engine.send(EngineMessage::LoadBank(bank_id));
    Some(format!(
        "placed {} on {layer_name} from {at}",
        match files.len() {
            1 => "it".to_string(),
            n => format!("{n} files"),
        }
    ))
}

/// The IDs of the elements on a layer, as the engine has them now.
fn element_ids(
    engine: &AudioEngineHandle,
    bank_id: runtime::BankId,
    cue_id: runtime::CueId,
    layer_id: u64,
) -> std::collections::HashSet<u64> {
    engine
        .session()
        .get_bank(bank_id)
        .and_then(|b| b.get_cue(cue_id))
        .and_then(|c| c.get_layer(layer_id))
        .map(|l| l.elements.iter().map(|e| e.id).collect())
        .unwrap_or_default()
}

/// Handle drag and drop operations
pub struct DragDropHandler;

impl DragDropHandler {
    /// Start dragging a clip
    pub fn start_clip_drag(
        state: &mut DawState,
        clip_id: u64,
        pointer_pos: egui::Pos2,
        clip_rect_min: egui::Pos2,
    ) {
        if state.selection.selected_clip_id == Some(clip_id) {
            state.interaction.dragging_clip = Some(ClipDragState {
                clip_id,
                offset: pointer_pos - clip_rect_min,
                lane: 0,
                total_lanes: 1,
            });
        }
    }

    /// Start dragging a clip with lane information
    pub fn start_clip_drag_with_lane(
        state: &mut DawState,
        clip_id: u64,
        pointer_pos: egui::Pos2,
        clip_rect_min: egui::Pos2,
        lane: usize,
        total_lanes: usize,
    ) {
        if state.selection.selected_clip_id == Some(clip_id) {
            state.interaction.dragging_clip = Some(ClipDragState {
                clip_id,
                offset: pointer_pos - clip_rect_min,
                lane,
                total_lanes,
            });
        }
    }

    /// Start dragging an element (handles multi-selection)
    pub fn start_element_drag(
        state: &mut DawState,
        element_id: u64,
        pointer_pos: egui::Pos2,
        element_rect_min: egui::Pos2,
    ) {
        // Check if this element is part of the current selection
        if state.selection.selected_element_id == Some(element_id)
            || state.selection.selected_element_ids.contains(&element_id)
        {
            // Find the element's current layer for tracking
            let original_layer_id = if let Some(current_cue) = state.current_cue() {
                current_cue
                    .layers
                    .iter()
                    .find(|layer| layer.elements.iter().any(|e| e.id == element_id))
                    .map(|layer| layer.id)
                    .unwrap_or(0)
            } else {
                0
            };

            state.interaction.dragging_element = Some(ElementDragState {
                element_id, // The primary element being dragged
                offset: pointer_pos - element_rect_min,
                original_layer_id,
            });
        }
    }

    /// Start resizing an element
    pub fn start_element_resize(state: &mut DawState, element_id: u64, edge: ElementEdge) {
        if state.selection.selected_element_id == Some(element_id) {
            // Find the element to get its current dimensions
            if let Some(current_cue) = state.current_cue() {
                for layer in &current_cue.layers {
                    for element in &layer.elements {
                        if element.id == element_id {
                            state.interaction.resizing_element = Some(ElementResizeState {
                                element_id,
                                edge,
                                original_start_samples: element.start_time_samples,
                                original_duration_samples: element.duration_samples,
                            });
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Handle asset drop onto timeline.
    ///
    /// Dropping onto an element adds the clip to that element. Dropping onto empty track space
    /// creates a new element there (and a new track first if the cue has none); the clip is
    /// loaded once the engine reports the new element (see `PendingDrop`).
    pub fn handle_asset_drop(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        asset_id: &str,
        drop_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
            return;
        };
        let Some(current_cue) = state.current_cue() else {
            return;
        };
        let layers = &current_cue.layers;

        let x_in_widget = drop_pos.x - timeline_rect.min.x;
        let raw_samples = state.viewport.view_offset_samples
            + pixels_to_samples(x_in_widget, state.viewport.zoom, state.sample_rate);
        let start_samples =
            snap_samples(raw_samples, state.snap_interval_samples, state.snap_enabled).max(0)
                as u64;

        let file_name = Path::new(asset_id)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Element");
        let mut pending = PendingDrop {
            bank_id,
            cue_id,
            asset_path: asset_id.to_string(),
            element_name: format!("{file_name} Element"),
            start_samples,
            // Size the element to the audio so the whole clip is audible.
            duration_samples: probe_wav_duration_samples(asset_id, state.sample_rate)
                .unwrap_or(state.sample_rate as u64)
                .max(1),
            stage: PendingDropStage::AwaitLayer {
                known_layers: layers.iter().map(|l| l.id).collect(),
            },
        };

        if layers.is_empty() {
            engine_handle.send(EngineMessage::AddLayerToCue { bank_id, cue_id });
            state.pending_drops.push(pending);
            return;
        }

        let track_idx = y_to_track_index(
            drop_pos.y,
            timeline_rect,
            state.config.ruler_height,
            state.config.track_height,
        )
        .min(layers.len() - 1);
        let layer = &layers[track_idx];
        let target = layer.elements.iter().find(|e| {
            start_samples >= e.start_time_samples
                && start_samples < e.start_time_samples + e.duration_samples.max(1)
        });

        if let Some(element) = target {
            let element_offset = start_samples - element.start_time_samples;
            let element_id = element.id;
            engine_handle.load_clip(bank_id, cue_id, element_id, asset_id, element_offset);
        } else {
            let layer_id = layer.id;
            pending.stage = PendingDropStage::AwaitElement {
                layer_id,
                known_elements: layer.elements.iter().map(|e| e.id).collect(),
            };
            send_add_element(engine_handle, &pending, layer_id);
            state.pending_drops.push(pending);
        }
    }

    /// Handle clip drag completion
    pub fn complete_clip_drag(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        new_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(drag) = state.interaction.dragging_clip.take()
            && let Some(drop) =
                plan_clip_drop(state, drag.clip_id, new_pos - drag.offset, timeline_rect)
        {
            apply_clip_drop(state, engine_handle, drag.clip_id, &drop);
        }
    }

    /// Handle element drag completion
    pub fn complete_element_drag(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        new_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(drag_state) = &state.interaction.dragging_element {
            let new_element_pos = new_pos - drag_state.offset;
            let new_track_idx = y_to_track_index(
                new_element_pos.y,
                timeline_rect,
                state.config.ruler_height,
                state.config.track_height,
            );

            let x_pos = new_element_pos.x - timeline_rect.left();
            let raw_start = state.viewport.view_offset_samples
                + pixels_to_samples(x_pos, state.viewport.zoom, state.sample_rate);
            let new_start_samples =
                snap_samples(raw_start, state.snap_interval_samples, state.snap_enabled);

            let primary_element_id = drag_state.element_id;

            // Get the current layers from cue
            let layers = if let Some(current_cue) = state.current_cue() {
                &current_cue.layers
            } else {
                // No cue selected - can't move elements
                state.interaction.dragging_element = None;
                return;
            };

            // Find the primary element's original position and track
            let mut primary_element_original_start = 0u64;
            let mut primary_element_original_track_idx = 0usize;

            for (track_idx, layer) in layers.iter().enumerate() {
                for element in &layer.elements {
                    if element.id == primary_element_id {
                        primary_element_original_start = element.start_time_samples;
                        primary_element_original_track_idx = track_idx;
                        break;
                    }
                }
            }

            // Calculate deltas
            let time_delta = new_start_samples - primary_element_original_start as i64;
            let track_delta = new_track_idx as i32 - primary_element_original_track_idx as i32;

            // Move all selected elements (as Delete and Duplicate see them) by the same deltas
            for element_id in crate::handlers::commands::selected_elements(state) {
                for (track_idx, layer) in layers.iter().enumerate() {
                    for element in &layer.elements {
                        if element.id == element_id {
                            // Calculate new position for this specific element
                            let element_new_start =
                                (element.start_time_samples as i64 + time_delta).max(0) as u64;

                            // Calculate new track for this specific element
                            let element_new_track_idx = (track_idx as i32 + track_delta)
                                .max(0)
                                .min(layers.len() as i32 - 1)
                                as usize;
                            let element_new_layer_id = layers[element_new_track_idx].id;

                            if let (Some(bank_id), Some(cue_id)) =
                                (state.current_bank_id, state.current_cue_id)
                            {
                                engine_handle.send(EngineMessage::MoveElementInCue {
                                    bank_id,
                                    cue_id,
                                    element_id,
                                    new_layer_id: element_new_layer_id,
                                    new_start_time_samples: element_new_start,
                                    new_duration_samples: element.duration_samples,
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }

        state.interaction.dragging_element = None;
    }

    /// Handle element resize completion
    pub fn complete_element_resize(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        mouse_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        if let Some(resize_state) = &state.interaction.resizing_element {
            let x_pos = mouse_pos.x - timeline_rect.left();
            let raw_pos = state.viewport.view_offset_samples
                + pixels_to_samples(x_pos, state.viewport.zoom, state.sample_rate);
            let new_position_samples =
                snap_samples(raw_pos, state.snap_interval_samples, state.snap_enabled);

            let element_id = resize_state.element_id;
            let original_start = resize_state.original_start_samples as i64;
            let original_duration = resize_state.original_duration_samples;

            let (new_start_samples, new_duration_samples) = match resize_state.edge {
                ElementEdge::Left => {
                    // Resizing left edge: change start position and adjust duration
                    let new_start = new_position_samples.max(0) as u64;
                    let original_end = original_start + original_duration as i64;
                    let new_duration = (original_end - new_start as i64).max(1000) as u64; // Min 1000 samples
                    (new_start, new_duration)
                }
                ElementEdge::Right => {
                    // Resizing right edge: keep start position, change duration
                    let new_end = new_position_samples.max(original_start + 1000); // Min size
                    let new_duration = (new_end - original_start).max(1000) as u64;
                    (resize_state.original_start_samples, new_duration)
                }
            };

            // Get the current layers from cue
            let layer_id = if let Some(current_cue) = state.current_cue() {
                current_cue
                    .layers
                    .iter()
                    .find(|layer| layer.elements.iter().any(|e| e.id == element_id))
                    .map(|layer| layer.id)
                    .unwrap_or(0)
            } else {
                0
            };

            if let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) {
                engine_handle.send(EngineMessage::MoveElementInCue {
                    bank_id,
                    cue_id,
                    element_id,
                    new_layer_id: layer_id,
                    new_start_time_samples: new_start_samples,
                    new_duration_samples,
                });
            }
        }

        state.interaction.resizing_element = None;
    }

    /// Draw drag preview
    pub fn draw_drag_preview(
        state: &DawState,
        ui: &mut egui::Ui,
        pointer_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        // Draw clip drag preview: where the clip will land, and the element's new outline
        // if the drag stretches it.
        if let Some(drag_state) = &state.interaction.dragging_clip {
            let Some(drop) = plan_clip_drop(
                state,
                drag_state.clip_id,
                pointer_pos - drag_state.offset,
                timeline_rect,
            ) else {
                return;
            };
            let view = state.timeline_view(timeline_rect);
            let x = |t: u64| {
                view.rect.min.x
                    + (t as i64 - view.view_offset_samples) as f32 * view.zoom
                        / view.sample_rate as f32
            };
            let track_top = track_top_y(
                drop.track_index,
                timeline_rect,
                state.config.ruler_height,
                state.config.track_height,
            );
            let padding = state.config.clip_padding * 2.0;
            let clip_start = drop.element_start + drop.offset;
            let preview_rect = egui::Rect::from_min_max(
                egui::pos2(x(clip_start), track_top + padding),
                egui::pos2(
                    x(clip_start + drop.clip_length),
                    track_top + state.config.track_height - padding,
                ),
            );
            ui.painter().rect_stroke(
                preview_rect,
                5.0,
                egui::Stroke::new(2.0_f32, egui::Color32::YELLOW),
                egui::StrokeKind::Middle,
            );
            if let Some(stretch) = drop.stretch {
                let outline = egui::Rect::from_min_max(
                    egui::pos2(x(stretch.start), track_top + state.config.element_padding),
                    egui::pos2(
                        x(stretch.start + stretch.duration),
                        track_top + state.config.track_height - state.config.element_padding,
                    ),
                );
                ui.painter().rect_stroke(
                    outline,
                    3.0,
                    egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_BLUE),
                    egui::StrokeKind::Middle,
                );
            }
            return;
        }

        // Draw element drag preview
        if let Some(drag_state) = &state.interaction.dragging_element {
            let new_element_pos = pointer_pos - drag_state.offset;

            // Find the element being dragged to get its dimensions
            if let Some(current_cue) = state.current_cue() {
                for layer in &current_cue.layers {
                    for element in &layer.elements {
                        if element.id == drag_state.element_id {
                            let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
                            let element_width = if element.duration_samples == 0 {
                                200.0 // Default width for auto-sized elements
                            } else {
                                element.duration_samples as f32 * samples_to_pixels
                            };

                            let preview_rect = egui::Rect::from_min_size(
                                new_element_pos,
                                egui::vec2(element_width, state.config.track_height - 10.0),
                            );

                            ui.painter().rect_stroke(
                                preview_rect,
                                3.0,
                                egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_BLUE),
                                egui::StrokeKind::Middle,
                            );
                            return;
                        }
                    }
                }
            }
        }
    }
}

/// Where a dragged clip lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipDrop {
    pub element_id: u64,
    /// Position of the element's track among the cue's tracks.
    pub track_index: usize,
    /// Start of the element on the timeline, after any stretch.
    pub element_start: u64,
    /// The clip's new offset in the element.
    pub offset: u64,
    pub clip_length: u64,
    /// The clip's own element's new span, if the drag stretches it.
    pub stretch: Option<Stretch>,
}

/// A new span for the dragged clip's element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    pub start: u64,
    pub duration: u64,
    /// How much later the element's other clips sit in it (its start moved this much
    /// earlier), so they keep their place on the timeline.
    pub shift_others: u64,
}

/// Where the clip `clip_id` lands with its top-left corner dragged to `clip_pos`.
///
/// Onto another element: into that element. Anywhere else it stays in its own element and
/// moves only in time: within the element freely; pulled past an edge by no more than the
/// magnet distance, it stops at the edge; pulled further, the edge follows it (never into a
/// neighbouring element on the same track, where it stops instead). A clip already longer
/// than its element counts any pull to the right as past the edge.
pub fn plan_clip_drop(
    state: &DawState,
    clip_id: u64,
    clip_pos: egui::Pos2,
    timeline_rect: egui::Rect,
) -> Option<ClipDrop> {
    let cue = state.current_cue()?;
    let (home_index, home, clip) = cue.layers.iter().enumerate().find_map(|(index, layer)| {
        layer.elements.iter().find_map(|element| {
            let clip = element.clips.iter().find(|c| c.id == clip_id)?;
            Some((index, element, clip))
        })
    })?;
    let length = clip.length_samples;
    let raw = state.viewport.view_offset_samples
        + pixels_to_samples(
            clip_pos.x - timeline_rect.left(),
            state.viewport.zoom,
            state.sample_rate,
        );
    let mut t = snap_samples(raw, state.snap_interval_samples, state.snap_enabled) as u64;

    // Onto another element (on any track): into it.
    let track_index = y_to_track_index(
        clip_pos.y,
        timeline_rect,
        state.config.ruler_height,
        state.config.track_height,
    );
    if let Some(track) = cue.layers.get(track_index)
        && let Some(target_id) = find_element_at_position(t, track)
        && target_id != home.id
        && let Some(target) = track.elements.iter().find(|e| e.id == target_id)
    {
        return Some(ClipDrop {
            element_id: target.id,
            track_index,
            element_start: target.start_time_samples,
            offset: t.saturating_sub(target.start_time_samples),
            clip_length: length,
            stretch: None,
        });
    }

    // Within its own element, stretching it if pulled far enough past an edge.
    let magnet = pixels_to_samples(
        state.config.clip_magnet_px,
        state.viewport.zoom,
        state.sample_rate,
    )
    .max(0) as u64;
    let (start, end) = (home.start_time_samples, element_end(home));
    let neighbours = || {
        cue.layers[home_index]
            .elements
            .iter()
            .filter(|e| e.id != home.id)
    };
    // How far the element may grow either way before it meets another.
    let earliest = neighbours()
        .filter(|e| e.start_time_samples < start)
        .map(element_end)
        .max()
        .unwrap_or(0)
        .min(start);
    let latest = neighbours()
        .map(|e| e.start_time_samples)
        .filter(|&s| s >= end)
        .min()
        .unwrap_or(u64::MAX);
    let (mut new_start, mut new_end) = (start, end);
    if t < start {
        if start - t <= magnet {
            t = start;
        } else {
            new_start = t.max(earliest);
            t = new_start;
        }
    }
    // How far the clip is pulled past the right edge: for a clip that fits, how far its end
    // goes past; for one already sticking out, how far it moved right.
    let was_at = start + clip.element_offset_samples;
    let pushed = if was_at + length > end {
        t.saturating_sub(was_at)
    } else {
        (t + length).saturating_sub(end)
    };
    if pushed > 0 {
        if pushed <= magnet {
            t -= pushed; // stops at the edge (or stays where it stuck out)
        } else {
            // The edge follows, as far as the next element.
            new_end = (end + pushed).min(latest);
            t -= end + pushed - new_end;
        }
    }
    let stretch = (new_start != start || new_end != end).then_some(Stretch {
        start: new_start,
        duration: new_end - new_start,
        shift_others: start - new_start,
    });
    Some(ClipDrop {
        element_id: home.id,
        track_index: home_index,
        element_start: new_start,
        offset: t - new_start,
        clip_length: length,
        stretch,
    })
}

/// End of an element on the timeline (an auto-sized one ends with its last clip).
fn element_end(element: &runtime::ElementInfo) -> u64 {
    if element.duration_samples > 0 {
        return element.start_time_samples + element.duration_samples;
    }
    element
        .clips
        .iter()
        .map(|c| element.start_time_samples + c.element_offset_samples + c.length_samples)
        .max()
        .unwrap_or(element.start_time_samples)
}

/// Make a planned drop happen: stretch the element (keeping its other clips in place) and
/// move the clip. Sent together, so they undo as one step.
fn apply_clip_drop(
    state: &DawState,
    engine: &mut AudioEngineHandle,
    clip_id: u64,
    drop: &ClipDrop,
) {
    if let Some(stretch) = drop.stretch
        && let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id)
        && let Some(cue) = state.current_cue()
        && let Some(layer) = cue.layers.get(drop.track_index)
        && let Some(element) = layer.elements.iter().find(|e| e.id == drop.element_id)
    {
        engine.send(EngineMessage::MoveElementInCue {
            bank_id,
            cue_id,
            element_id: element.id,
            new_layer_id: layer.id,
            new_start_time_samples: stretch.start,
            new_duration_samples: stretch.duration,
        });
        if stretch.shift_others > 0 {
            for other in element.clips.iter().filter(|c| c.id != clip_id) {
                engine.send(EngineMessage::MoveClip {
                    clip_id: other.id,
                    new_element_offset_samples: other.element_offset_samples + stretch.shift_others,
                    new_element_id: element.id,
                });
            }
        }
    }
    engine.send(EngineMessage::MoveClip {
        clip_id,
        new_element_offset_samples: drop.offset,
        new_element_id: drop.element_id,
    });
}
