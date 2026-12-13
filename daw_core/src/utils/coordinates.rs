//! Coordinate conversion utilities for the timeline.

use crate::utils::geometry::{Pos, Rect, pos, vec2};

/// The visible part of the timeline: where it is on screen and which samples it shows.
#[derive(Debug, Clone, Copy)]
pub struct TimelineView {
    pub rect: Rect,
    pub view_offset_samples: i64,
    /// Pixels per second.
    pub zoom: f32,
    pub sample_rate: u32,
}

/// The track under `y`. Tracks start below the ruler; a `y` on the ruler counts as the
/// first track.
pub fn y_to_track_index(
    y: f32,
    timeline_rect: Rect,
    ruler_height: f32,
    track_height: f32,
) -> usize {
    // A negative float cast to usize saturates at 0.
    ((y - timeline_rect.top() - ruler_height) / track_height).floor() as usize
}

/// The top edge of a track, below the ruler.
pub fn track_top_y(
    track_index: usize,
    timeline_rect: Rect,
    ruler_height: f32,
    track_height: f32,
) -> f32 {
    timeline_rect.min.y + ruler_height + track_index as f32 * track_height
}

/// Calculate clip rectangle based on time and track position
pub fn calculate_clip_rect(
    view: &TimelineView,
    start_samples: u64,
    length_samples: u64,
    track_top: f32,
    track_height: f32,
    padding: f32,
) -> Rect {
    let TimelineView {
        rect: timeline_rect,
        view_offset_samples,
        zoom,
        sample_rate,
    } = *view;
    let samples_to_pixels = zoom / sample_rate as f32;
    let clip_start_x = (start_samples as i64 - view_offset_samples) as f32 * samples_to_pixels;
    let clip_end_x = clip_start_x + length_samples as f32 * samples_to_pixels;

    Rect::from_min_max(
        pos(timeline_rect.min.x + clip_start_x, track_top + padding),
        pos(
            timeline_rect.min.x + clip_end_x,
            track_top + track_height - padding,
        ),
    )
}

/// Calculate element rectangle using timeline positioning
pub fn calculate_element_rect(
    view: &TimelineView,
    start_samples: u64,
    duration_samples: u64,
    track_top: f32,
    track_height: f32,
    padding: f32,
) -> Rect {
    let TimelineView {
        rect: timeline_rect,
        view_offset_samples,
        zoom,
        sample_rate,
    } = *view;
    let samples_to_pixels = zoom / sample_rate as f32;
    let element_start_x = (start_samples as i64 - view_offset_samples) as f32 * samples_to_pixels;
    let element_width = if duration_samples == 0 {
        // If no explicit duration, span full visible area (legacy behavior)
        timeline_rect.width()
    } else {
        duration_samples as f32 * samples_to_pixels
    };

    Rect::from_min_size(
        pos(timeline_rect.min.x + element_start_x, track_top + padding),
        vec2(element_width, track_height - 2.0 * padding),
    )
}

/// Check if a point is within a rectangle
pub fn point_in_rect(point: Pos, rect: Rect) -> bool {
    rect.contains(point)
}

/// Convert pixels to samples using zoom level
pub fn pixels_to_samples(pixels: f32, zoom: f32, sample_rate: u32) -> i64 {
    (pixels * (sample_rate as f32 / zoom)) as i64
}

/// Find which element (if any) a timeline position falls within: from its start up to, not
/// including, its end.
pub fn find_element_at_position(
    timeline_position_samples: u64,
    track: &opentone_runtime::LayerInfo,
) -> Option<u64> {
    for element in &track.elements {
        let element_start = element.start_time_samples;
        let element_end = if element.duration_samples == 0 {
            // Auto-sized element spans to end of its clips or a default size
            element
                .clips
                .iter()
                .map(|clip| {
                    element.start_time_samples + clip.element_offset_samples + clip.length_samples
                })
                .max()
                .unwrap_or(element_start + 48000) // Default 1 second if no clips
        } else {
            element_start + element.duration_samples
        };

        // Half-open: an element's end is where the next one may start.
        if timeline_position_samples >= element_start && timeline_position_samples < element_end {
            return Some(element.id);
        }
    }
    None
}

/// Check if a position is near an element's edge (for resizing)
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementEdge {
    Left,
    Right,
}

pub fn check_element_edge(
    view: &TimelineView,
    mouse_x: f32,
    element_start_samples: u64,
    element_duration_samples: u64,
    edge_tolerance: f32,
) -> Option<ElementEdge> {
    let TimelineView {
        rect: timeline_rect,
        view_offset_samples,
        zoom,
        sample_rate,
    } = *view;
    let samples_to_pixels = zoom / sample_rate as f32;
    let element_start_x = timeline_rect.min.x
        + (element_start_samples as i64 - view_offset_samples) as f32 * samples_to_pixels;

    let element_width = if element_duration_samples == 0 {
        200.0 // Default width for auto-sized elements
    } else {
        element_duration_samples as f32 * samples_to_pixels
    };

    let element_end_x = element_start_x + element_width;

    // Check left edge
    if (mouse_x - element_start_x).abs() <= edge_tolerance {
        return Some(ElementEdge::Left);
    }

    // Check right edge
    if (mouse_x - element_end_x).abs() <= edge_tolerance {
        return Some(ElementEdge::Right);
    }

    None
}

/// Calculate ruler tick position
pub fn calculate_ruler_tick_x(
    time_seconds: f64,
    view_start_seconds: f64,
    zoom: f32,
    timeline_rect: Rect,
) -> f32 {
    timeline_rect.min.x + ((time_seconds - view_start_seconds) * zoom as f64) as f32
}

/// Snap a sample position to the nearest grid interval if snapping enabled.
pub fn snap_samples(pos: i64, interval: u64, enabled: bool) -> i64 {
    if !enabled || interval == 0 {
        return pos.max(0);
    }
    let interval_i = interval as i64;
    let snapped = ((pos + interval_i / 2) / interval_i) * interval_i; // round to nearest
    snapped.max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_start_below_the_ruler() {
        let rect = Rect::from_min_size(pos(0.0, 100.0), vec2(500.0, 300.0));
        let (ruler, track) = (25.0, 80.0);
        assert_eq!(track_top_y(1, rect, ruler, track), 205.0);
        // The whole of each track maps to it, down to its last pixel.
        assert_eq!(y_to_track_index(126.0, rect, ruler, track), 0);
        assert_eq!(y_to_track_index(204.0, rect, ruler, track), 0);
        assert_eq!(y_to_track_index(205.0, rect, ruler, track), 1);
        assert_eq!(y_to_track_index(110.0, rect, ruler, track), 0, "the ruler");
    }
}
