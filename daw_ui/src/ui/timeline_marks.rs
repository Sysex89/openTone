//! Markers, tempo markers and jump regions, on a strip along the top of the ruler: drawn, selected and
//! dragged there (edits go to the engine as the drag goes on, as one undo step), with each
//! marker's line drawn down through the lanes.

use crate::ui::geometry::ToCore;
use opentone_runtime::{AudioEngineHandle, Jump, JumpTo, TempoMarker};

use crate::ui::context_menu::ContextMenu;
use opentone_core::handlers::mark_drag::{self, JumpPart, MarkDrag};
use opentone_core::state::{DawState, MenuTarget};
use opentone_core::utils::coordinates::pixels_to_samples;

/// Height of the strip at the top of the ruler: markers above, jump regions below.
pub const STRIP_HEIGHT: f32 = 20.0;
/// Height of the markers' row.
const MARKER_ROW: f32 = 11.0;
/// How near a jump region's edge the pointer must be to resize it, in pixels.
const EDGE_GRAB: f32 = 5.0;

/// What a tempo marker shows: its tempo and metre.
pub fn tempo_text(tempo: &TempoMarker) -> String {
    let bpm = format!("{:.3}", tempo.bpm);
    let bpm = bpm.trim_end_matches('0').trim_end_matches('.');
    format!("{bpm} {}/{}", tempo.beats_per_bar, tempo.beat_unit)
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
    let view = state.timeline_view(timeline_rect.to_core());
    let strip = Strip {
        painter: ui.painter_at(egui::Rect::from_min_max(
            timeline_rect.min,
            egui::pos2(timeline_rect.max.x, timeline_rect.top() + STRIP_HEIGHT),
        )),
        timeline: timeline_rect,
        top: timeline_rect.top(),
        offset: view.view_offset_samples,
        pixels_per_sample: view.zoom / view.sample_rate as f32,
    };
    let mut menu = None;
    for jump in &jumps {
        menu = jump_region(state, ui, &strip, jump, &markers).or(menu);
    }
    for marker in &markers {
        menu = marker_flag(state, ui, &strip, marker).or(menu);
    }
    for marker in &tempo {
        menu = tempo_flag(state, ui, &strip, marker).or(menu);
    }
    if let Some((pos, target)) = menu {
        ContextMenu::open(state, pos, target);
    }
    follow_drag(state, engine, ui);
}

/// The strip being drawn: where, and how samples map to its x.
struct Strip {
    painter: egui::Painter,
    timeline: egui::Rect,
    top: f32,
    offset: i64,
    pixels_per_sample: f32,
}

impl Strip {
    fn x_of(&self, samples: u64) -> f32 {
        self.timeline.min.x + (samples as i64 - self.offset) as f32 * self.pixels_per_sample
    }

    /// Whether something drawn from `left` to `right` can be seen.
    fn shows(&self, left: f32, right: f32) -> bool {
        right >= self.timeline.min.x && left <= self.timeline.max.x
    }
}

/// A click selects a mark, a right-click selects it and opens its menu (returned, to open
/// once the strip is drawn), and a drag (not while a loop end is held) selects it and
/// starts `drag`.
fn mark_input(
    state: &mut DawState,
    ui: &egui::Ui,
    response: &egui::Response,
    select: impl Fn(&mut DawState),
    target: MenuTarget,
    drag: impl FnOnce() -> MarkDrag,
) -> Option<(egui::Pos2, MenuTarget)> {
    if response.clicked() {
        select(state);
    }
    let mut menu = None;
    if response.secondary_clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        select(state);
        menu = Some((pos, target));
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && state.interaction.loop_drag.is_none()
        && ui.input(|i| i.pointer.press_origin()).is_some()
    {
        select(state);
        state.interaction.mark_drag = Some(drag());
    }
    menu
}

/// A jump region along the strip's lower half, with a notch where it lands and a few words
/// on what it does; its edges and body drag.
fn jump_region(
    state: &mut DawState,
    ui: &egui::Ui,
    strip: &Strip,
    jump: &Jump,
    markers: &[opentone_runtime::Marker],
) -> Option<(egui::Pos2, MenuTarget)> {
    let (left, right) = (strip.x_of(jump.start), strip.x_of(jump.end));
    let rect = egui::Rect::from_min_max(
        egui::pos2(left, strip.top + MARKER_ROW + 1.0),
        egui::pos2(right.max(left + 2.0), strip.top + STRIP_HEIGHT - 1.0),
    );
    if !strip.shows(rect.min.x, rect.max.x) {
        return None;
    }
    let theme = crate::ui::theme::for_ui(ui);
    let color = if state.selection.selected_jump_id == Some(jump.id) {
        theme.mark_selected
    } else {
        theme.jump_region
    };
    strip.painter.rect_filled(rect, 2.0, color);
    // Where it lands (as the engine finds it: the earliest marker of the name).
    let landing = match &jump.to {
        JumpTo::Start => Some(jump.start),
        JumpTo::Marker(name) => markers
            .iter()
            .filter(|m| &m.name == name)
            .map(|m| m.position)
            .min(),
    };
    if let Some(at) = landing {
        let (x, y) = (strip.x_of(at), strip.top + STRIP_HEIGHT);
        let notch = vec![
            egui::pos2(x, y),
            egui::pos2(x - 4.0, y - 5.0),
            egui::pos2(x + 4.0, y - 5.0),
        ];
        strip.painter.add(egui::Shape::convex_polygon(
            notch,
            color,
            egui::Stroke::NONE,
        ));
    }
    strip.painter.text(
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
            "Jump region: {}. Click to edit it in the inspector; drag to move it or its edges",
            jump_summary(jump)
        ));
    let part_at = |x: f32| mark_drag::jump_part(x, rect.left(), rect.right(), EDGE_GRAB);
    if response
        .hover_pos()
        .is_some_and(|p| part_at(p.x) != JumpPart::Body)
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let origin = ui.input(|i| i.pointer.press_origin());
    mark_input(
        state,
        ui,
        &response,
        |state| state.select_jump(jump.id),
        MenuTarget::Jump { jump_id: jump.id },
        || MarkDrag::Jump {
            from: jump.clone(),
            part: origin.map_or(JumpPart::Body, |o| part_at(o.x)),
            sent: None,
        },
    )
}

/// A marker's flag and name along the strip's top row; it drags.
fn marker_flag(
    state: &mut DawState,
    ui: &egui::Ui,
    strip: &Strip,
    marker: &opentone_runtime::Marker,
) -> Option<(egui::Pos2, MenuTarget)> {
    let x = strip.x_of(marker.position);
    // Its label reaches about 100 px right of it.
    if !strip.shows(x, x + 100.0) {
        return None;
    }
    let theme = crate::ui::theme::for_ui(ui);
    let color = if state.selection.selected_marker_id == Some(marker.id) {
        theme.mark_selected
    } else {
        theme.marker
    };
    let top = strip.top;
    let flag = vec![
        egui::pos2(x, top + 1.0),
        egui::pos2(x + 7.0, top + MARKER_ROW / 2.0),
        egui::pos2(x, top + MARKER_ROW),
    ];
    strip
        .painter
        .add(egui::Shape::convex_polygon(flag, color, egui::Stroke::NONE));
    let label = strip.painter.text(
        egui::pos2(x + 9.0, top + MARKER_ROW / 2.0),
        egui::Align2::LEFT_CENTER,
        &marker.name,
        egui::FontId::proportional(10.0),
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
    mark_input(
        state,
        ui,
        &response,
        |state| state.select_marker(marker.id),
        MenuTarget::Marker {
            marker_id: marker.id,
        },
        || MarkDrag::Marker {
            id: marker.id,
            name: marker.name.clone(),
            from: marker.position,
            sent: None,
        },
    )
}

/// A tempo marker's square and tempo along the strip's top row; it drags.
fn tempo_flag(
    state: &mut DawState,
    ui: &egui::Ui,
    strip: &Strip,
    marker: &TempoMarker,
) -> Option<(egui::Pos2, MenuTarget)> {
    let x = strip.x_of(marker.position);
    // Its label reaches about 100 px right of it.
    if !strip.shows(x, x + 100.0) {
        return None;
    }
    let theme = crate::ui::theme::for_ui(ui);
    let color = if state.selection.selected_tempo_id == Some(marker.id) {
        theme.mark_selected
    } else {
        theme.ruler_text
    };
    let top = strip.top;
    let square = egui::Rect::from_min_size(
        egui::pos2(x, top + 2.0),
        egui::vec2(MARKER_ROW - 4.0, MARKER_ROW - 4.0),
    );
    strip.painter.rect_filled(square, 1.0, color);
    let text = tempo_text(marker);
    let label = strip.painter.text(
        egui::pos2(square.right() + 2.0, top + MARKER_ROW / 2.0),
        egui::Align2::LEFT_CENTER,
        &text,
        egui::FontId::proportional(10.0),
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
    mark_input(
        state,
        ui,
        &response,
        |state| state.select_tempo(marker.id),
        MenuTarget::Tempo {
            tempo_id: marker.id,
        },
        || MarkDrag::Tempo {
            from: marker.clone(),
            sent: None,
        },
    )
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
pub fn op_text(op: opentone_runtime::CmpOp) -> &'static str {
    match op {
        opentone_runtime::CmpOp::Lt => "<",
        opentone_runtime::CmpOp::Le => "<=",
        opentone_runtime::CmpOp::Eq => "=",
        opentone_runtime::CmpOp::Ge => ">=",
        opentone_runtime::CmpOp::Gt => ">",
        opentone_runtime::CmpOp::Ne => "!=",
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
    let (Some(origin), Some(now)) =
        ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()))
    else {
        return;
    };
    let delta = pixels_to_samples(now.x - origin.x, state.viewport.zoom, state.sample_rate);
    mark_drag::send(state, engine, delta);
}

/// Each marker's line, from the ruler down through the lanes.
pub fn draw_marker_lines(state: &DawState, ui: &egui::Ui, timeline_rect: egui::Rect) {
    let Some(cue) = state.current_cue() else {
        return;
    };
    let view = state.timeline_view(timeline_rect.to_core());
    let pixels_per_sample = view.zoom / view.sample_rate as f32;
    let stroke = egui::Stroke::new(1.0, crate::ui::theme::for_ui(ui).marker_line);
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
