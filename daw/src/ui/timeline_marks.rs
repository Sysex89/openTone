//! Markers, tempo markers and jump regions, on a strip along the top of the ruler: drawn, selected and
//! dragged there (edits go to the engine as the drag goes on, as one undo step), with each
//! marker's line drawn down through the lanes.

use eframe::egui;
use runtime::{AudioEngineHandle, EngineMessage, Jump, JumpTo, TempoMarker};

use crate::state::{DawState, MenuTarget};
use crate::ui::context_menu::ContextMenu;
use crate::utils::coordinates::pixels_to_samples;

/// Height of the strip at the top of the ruler: markers above, jump regions below.
pub const STRIP_HEIGHT: f32 = 20.0;
/// Height of the markers' row.
const MARKER_ROW: f32 = 11.0;
/// How near a jump region's edge the pointer must be to resize it, in pixels.
const EDGE_GRAB: f32 = 5.0;

/// Which kind of thing on the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Marker,
    Jump,
    Tempo,
}

/// What a tempo marker shows: its tempo and metre.
pub fn tempo_text(tempo: &TempoMarker) -> String {
    let bpm = format!("{:.3}", tempo.bpm);
    let bpm = bpm.trim_end_matches('0').trim_end_matches('.');
    format!("{bpm} {}/{}", tempo.beats_per_bar, tempo.beat_unit)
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

/// Draw the strip along the top of `timeline_rect` and handle clicks and drags on it.
pub fn show(
    state: &mut DawState,
    engine: &mut AudioEngineHandle,
    ui: &mut egui::Ui,
    timeline_rect: egui::Rect,
) {
    let Some(cue) = state.current_cue() else {
        return;
    };
    let (markers, jumps, tempo) = (cue.markers.clone(), cue.jumps.clone(), cue.tempo.clone());
    let view = state.timeline_view(timeline_rect.into());
    let pixels_per_sample = view.zoom / view.sample_rate as f32;
    let x_of = |samples: u64| {
        timeline_rect.min.x + (samples as i64 - view.view_offset_samples) as f32 * pixels_per_sample
    };
    let top = timeline_rect.top();
    let painter = ui.painter_at(egui::Rect::from_min_max(
        timeline_rect.min,
        egui::pos2(timeline_rect.max.x, top + STRIP_HEIGHT),
    ));
    let theme = state.theme.clone();
    let selected = (
        state.selection.selected_marker_id,
        state.selection.selected_jump_id,
        state.selection.selected_tempo_id,
    );
    let font = egui::FontId::proportional(10.0);
    let mut menu = None;

    for jump in &jumps {
        let rect = egui::Rect::from_min_max(
            egui::pos2(x_of(jump.start), top + MARKER_ROW + 1.0),
            egui::pos2(
                x_of(jump.end).max(x_of(jump.start) + 2.0),
                top + STRIP_HEIGHT - 1.0,
            ),
        );
        if rect.max.x < timeline_rect.min.x || rect.min.x > timeline_rect.max.x {
            continue;
        }
        let color = if selected.1 == Some(jump.id) {
            theme.mark_selected
        } else {
            theme.jump_region
        };
        painter.rect_filled(rect, 2.0, color);
        // Where it lands: a notch below the strip's lower edge.
        let landing = match &jump.to {
            JumpTo::Start => Some(jump.start),
            JumpTo::Marker(name) => markers
                .iter()
                .filter(|m| &m.name == name)
                .map(|m| m.position)
                .min(),
        };
        if let Some(at) = landing {
            let x = x_of(at);
            let y = top + STRIP_HEIGHT;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x, y),
                    egui::pos2(x - 4.0, y - 5.0),
                    egui::pos2(x + 4.0, y - 5.0),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        painter.text(
            rect.left_center() + egui::vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            jump_summary(jump),
            egui::FontId::proportional(8.0),
            egui::Color32::WHITE,
        );
        let response = ui
            .interact(
                rect,
                ui.scope_id().with(("jump", jump.id)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "Jump region: {}. Click to edit it in the inspector; drag to move it or its \
                 edges",
                jump_summary(jump)
            ));
        let part_at = |x: f32| {
            if (x - rect.left()).abs() <= EDGE_GRAB {
                JumpPart::Start
            } else if (x - rect.right()).abs() <= EDGE_GRAB {
                JumpPart::End
            } else {
                JumpPart::Body
            }
        };
        if response
            .hover_pos()
            .is_some_and(|p| part_at(p.x) != JumpPart::Body)
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if response.clicked() {
            state.select_jump(jump.id);
        }
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            state.select_jump(jump.id);
            menu = Some((pos, MenuTarget::Jump { jump_id: jump.id }));
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            state.select_jump(jump.id);
            state.interaction.mark_drag = Some(MarkDrag::Jump {
                from: jump.clone(),
                part: part_at(origin.x),
                sent: None,
            });
        }
    }

    for marker in &markers {
        let x = x_of(marker.position);
        if x < timeline_rect.min.x - 100.0 || x > timeline_rect.max.x {
            continue;
        }
        let color = if selected.0 == Some(marker.id) {
            theme.mark_selected
        } else {
            theme.marker
        };
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(x, top + 1.0),
                egui::pos2(x + 7.0, top + MARKER_ROW / 2.0),
                egui::pos2(x, top + MARKER_ROW),
            ],
            color,
            egui::Stroke::NONE,
        ));
        let label = painter.text(
            egui::pos2(x + 9.0, top + MARKER_ROW / 2.0),
            egui::Align2::LEFT_CENTER,
            &marker.name,
            font.clone(),
            color,
        );
        let rect = egui::Rect::from_min_max(
            egui::pos2(x - 3.0, top),
            egui::pos2(label.right().max(x + 8.0), top + MARKER_ROW),
        );
        let response = ui
            .interact(
                rect,
                ui.scope_id().with(("marker", marker.id)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "Marker \"{}\". Click to edit it in the inspector; drag to move it",
                marker.name
            ));
        if response.clicked() {
            state.select_marker(marker.id);
        }
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            state.select_marker(marker.id);
            menu = Some((
                pos,
                MenuTarget::Marker {
                    marker_id: marker.id,
                },
            ));
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            state.select_marker(marker.id);
            state.interaction.mark_drag = Some(MarkDrag::Marker {
                id: marker.id,
                name: marker.name.clone(),
                from: marker.position,
                sent: None,
            });
        }
    }
    for marker in &tempo {
        let x = x_of(marker.position);
        if x < timeline_rect.min.x - 100.0 || x > timeline_rect.max.x {
            continue;
        }
        let color = if selected.2 == Some(marker.id) {
            theme.mark_selected
        } else {
            theme.ruler_text
        };
        let square = egui::Rect::from_min_size(
            egui::pos2(x, top + 2.0),
            egui::vec2(MARKER_ROW - 4.0, MARKER_ROW - 4.0),
        );
        painter.rect_filled(square, 1.0, color);
        let text = tempo_text(marker);
        let label = painter.text(
            egui::pos2(square.right() + 2.0, top + MARKER_ROW / 2.0),
            egui::Align2::LEFT_CENTER,
            &text,
            font.clone(),
            color,
        );
        let rect = egui::Rect::from_min_max(
            egui::pos2(x - 3.0, top),
            egui::pos2(label.right(), top + MARKER_ROW),
        );
        let response = ui
            .interact(
                rect,
                ui.scope_id().with(("tempo", marker.id)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "Tempo marker: {text} from here on. Click to edit it in the inspector; drag to \
                 move it"
            ));
        if response.clicked() {
            state.select_tempo(marker.id);
        }
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            state.select_tempo(marker.id);
            menu = Some((
                pos,
                MenuTarget::Tempo {
                    tempo_id: marker.id,
                },
            ));
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            state.select_tempo(marker.id);
            state.interaction.mark_drag = Some(MarkDrag::Tempo {
                from: marker.clone(),
                sent: None,
            });
        }
    }
    if let Some((pos, target)) = menu {
        ContextMenu::open(state, pos, target);
    }
    follow_drag(state, engine, ui);
}

/// A few words on what a jump region does.
pub fn jump_summary(jump: &Jump) -> String {
    let when = match &jump.condition {
        None => "always".to_string(),
        Some(c) => format!("while {} {} {}", c.key, op_text(c.op), c.value),
    };
    let to = match &jump.to {
        JumpTo::Start => "loops".to_string(),
        JumpTo::Marker(name) => format!("to {name}"),
    };
    format!("{to} {when}")
}

/// A comparison as it reads.
pub fn op_text(op: runtime::CmpOp) -> &'static str {
    match op {
        runtime::CmpOp::Lt => "<",
        runtime::CmpOp::Le => "<=",
        runtime::CmpOp::Eq => "=",
        runtime::CmpOp::Ge => ">=",
        runtime::CmpOp::Gt => ">",
        runtime::CmpOp::Ne => "!=",
    }
}

/// Send what a drag on the strip has reached; end it when the button is let go.
fn follow_drag(state: &mut DawState, engine: &mut AudioEngineHandle, ui: &egui::Ui) {
    if state.interaction.mark_drag.is_none() {
        return;
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        state.interaction.mark_drag = None;
        return;
    }
    let (Some(bank_id), Some(cue_id)) = (state.current_bank_id, state.current_cue_id) else {
        return;
    };
    let (Some(origin), Some(now)) =
        ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()))
    else {
        return;
    };
    let delta = pixels_to_samples(now.x - origin.x, state.viewport.zoom, state.sample_rate);
    let snapper = state.snapper();
    let snap = |pos: i64| snapper.snap(pos).max(0) as u64;
    let Some(drag) = &mut state.interaction.mark_drag else {
        return;
    };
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
            if sent.is_some() {
                engine.continue_undo_step();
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
            if sent.is_some() {
                engine.continue_undo_step();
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
            if sent.is_some() {
                engine.continue_undo_step();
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
    engine.send(message);
}

/// Each marker's line, from the ruler down through the lanes.
pub fn draw_marker_lines(state: &DawState, ui: &egui::Ui, timeline_rect: egui::Rect) {
    let Some(cue) = state.current_cue() else {
        return;
    };
    let view = state.timeline_view(timeline_rect.into());
    let pixels_per_sample = view.zoom / view.sample_rate as f32;
    let stroke = egui::Stroke::new(1.0, state.theme.marker_line);
    for marker in &cue.markers {
        let x = timeline_rect.min.x
            + (marker.position as i64 - view.view_offset_samples) as f32 * pixels_per_sample;
        if x < timeline_rect.min.x || x > timeline_rect.max.x {
            continue;
        }
        ui.painter().line_segment(
            [
                egui::pos2(x, timeline_rect.top() + STRIP_HEIGHT),
                egui::pos2(x, timeline_rect.bottom()),
            ],
            stroke,
        );
    }
}
