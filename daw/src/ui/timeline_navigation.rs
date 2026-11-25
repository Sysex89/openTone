//! Moving the timeline's view: scrolling, zooming, zoom-to-fit and following the playhead.

use crate::state::DawState;
use crate::utils::coordinates::pixels_to_samples;
use eframe::egui;

/// Zoom per point of vertical wheel movement: one mouse-wheel notch (40 points in egui) zooms
/// by about 10%, and a touchpad's small steps zoom smoothly.
const WHEEL_ZOOM_PER_POINT: f32 = 0.0025;

/// Share of the visible width left before the playhead when the view turns the page.
const FOLLOW_LEAD: f32 = 0.1;

/// Share of the visible width left empty after the content by zoom-to-fit.
const FIT_MARGIN: f32 = 0.05;

/// Scroll and zoom with the wheel or touchpad while the pointer is over the timeline:
/// vertical movement zooms around the pointer (as do Ctrl+wheel and pinching), horizontal
/// movement (Shift+wheel, two-finger sideways) scrolls through time.
pub fn handle_scroll_and_zoom(state: &mut DawState, ui: &egui::Ui, response: &egui::Response) {
    // Over the timeline's area, elements and clips included (they are widgets on top of it,
    // so `response.hovered()` would be false there); a popup or modal above still blocks it.
    if !ui.rect_contains_pointer(response.rect) {
        return;
    }
    let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let (scroll, zoom_delta, command) =
        ui.input(|i| (i.raw_scroll_delta, i.zoom_delta(), i.modifiers.command));
    // With Ctrl held egui reports the wheel as zoom (`zoom_delta`); it is in the raw scroll
    // delta too, so take it from one place only.
    let factor = if command || zoom_delta != 1.0 {
        zoom_delta
    } else {
        (scroll.y * WHEEL_ZOOM_PER_POINT).exp()
    };
    if factor != 1.0 {
        zoom_around(state, pointer.x - response.rect.min.x, factor);
    }
    if !command && scroll.x != 0.0 {
        scroll_by_pixels(state, -scroll.x);
    }
    clamp_offset(state);
}

/// Pan by dragging with the middle button, from a press on the timeline. Read from the
/// pointer rather than a drag-sensing widget, so the timeline's background does not take
/// primary-button drags from the tracks drawn on it.
pub fn handle_middle_drag(state: &mut DawState, ui: &egui::Ui, response: &egui::Response) {
    let (down, origin, delta) = ui.input(|i| {
        (
            i.pointer.button_down(egui::PointerButton::Middle),
            i.pointer.press_origin(),
            i.pointer.delta(),
        )
    });
    if down && origin.is_some_and(|p| response.rect.contains(p)) && delta.x != 0.0 {
        scroll_by_pixels(state, -delta.x);
        clamp_offset(state);
    }
}

/// Multiply the zoom by `factor`, keeping the time at `x` pixels into the timeline in place.
fn zoom_around(state: &mut DawState, x: f32, factor: f32) {
    let viewport = &mut state.viewport;
    let old_zoom = viewport.zoom;
    viewport.zoom = (old_zoom * factor).clamp(state.config.min_zoom, state.config.max_zoom);
    let time_at_x =
        viewport.view_offset_samples + pixels_to_samples(x, old_zoom, state.sample_rate);
    viewport.view_offset_samples =
        time_at_x - pixels_to_samples(x, viewport.zoom, state.sample_rate);
}

/// Move the view later in time by `pixels` (earlier if negative).
fn scroll_by_pixels(state: &mut DawState, pixels: f32) {
    state.viewport.view_offset_samples +=
        pixels_to_samples(pixels, state.viewport.zoom, state.sample_rate);
}

fn clamp_offset(state: &mut DawState) {
    state.viewport.view_offset_samples = state.viewport.view_offset_samples.max(0);
}

/// Where the current cue's content ends: the last element end, or the loop end if the loop
/// reaches further. `None` for an empty cue.
fn content_end(state: &DawState) -> Option<u64> {
    let cue = state.current_cue()?;
    let elements_end = cue
        .layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .map(|e| e.start_time_samples + e.duration_samples)
        .max();
    let loop_end = state.loop_enabled.then_some(state.loop_end);
    elements_end.max(loop_end).filter(|&end| end > 0)
}

/// Show the whole cue, from the start to the end of its content, in the visible width.
/// An empty cue gets the default zoom.
pub fn zoom_to_fit(state: &mut DawState) {
    let width = state.viewport.timeline_rect.width();
    state.viewport.view_offset_samples = 0;
    state.viewport.zoom = match content_end(state) {
        Some(end) if width > 0.0 => {
            let seconds = end as f32 / state.sample_rate as f32;
            width * (1.0 - FIT_MARGIN) / seconds
        }
        _ => state.config.default_zoom,
    }
    .clamp(state.config.min_zoom, state.config.max_zoom);
}

/// With following on, turn the page when the playhead moves out of view from a visible
/// position (playing past the right edge, a loop wrapping to an earlier start, Return to
/// Start). Moving the view yourself, or zooming, never pulls it back to the playhead.
pub fn follow_playhead(state: &mut DawState) {
    let playhead = state.playhead_position;
    let last = std::mem::replace(&mut state.viewport.last_playhead, playhead);
    let width = state.viewport.timeline_rect.width();
    if !state.viewport.follow_playhead || playhead == last || width <= 0.0 {
        return;
    }
    let start = state.viewport.view_offset_samples;
    let span = pixels_to_samples(width, state.viewport.zoom, state.sample_rate);
    let visible = |t: u64| (start..start + span).contains(&(t as i64));
    if visible(last) && !visible(playhead) {
        let lead = pixels_to_samples(width * FOLLOW_LEAD, state.viewport.zoom, state.sample_rate);
        state.viewport.view_offset_samples = (playhead as i64 - lead).max(0);
    }
}
