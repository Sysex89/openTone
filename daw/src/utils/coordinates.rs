use eframe::egui;

/// Coordinate conversion utilities for timeline

/// Calculate track index from Y coordinate
pub fn y_to_track_index(y: f32, timeline_rect: egui::Rect, track_height: f32) -> usize {
    ((y - timeline_rect.top()) / track_height).floor() as usize
}

/// Calculate track top Y coordinate
pub fn track_top_y(track_index: usize, timeline_rect: egui::Rect, track_height: f32) -> f32 {
    timeline_rect.min.y + track_index as f32 * track_height
}

/// Calculate clip rectangle based on time and track position
pub fn calculate_clip_rect(
    start_samples: u64,
    length_samples: u64,
    track_top: f32,
    track_height: f32,
    view_offset_samples: i64,
    zoom: f32,
    sample_rate: u32,
    timeline_rect: egui::Rect,
    padding: f32,
) -> egui::Rect {
    let samples_to_pixels = zoom / sample_rate as f32;
    let clip_start_x = (start_samples as i64 - view_offset_samples) as f32 * samples_to_pixels;
    let clip_end_x = clip_start_x + length_samples as f32 * samples_to_pixels;
    
    egui::Rect::from_min_max(
        egui::pos2(timeline_rect.min.x + clip_start_x, track_top + padding),
        egui::pos2(timeline_rect.min.x + clip_end_x, track_top + track_height - padding),
    )
}

/// Calculate element rectangle using timeline positioning
pub fn calculate_element_rect(
    start_samples: u64,
    duration_samples: u64,
    track_top: f32,
    track_height: f32,
    view_offset_samples: i64,
    zoom: f32,
    sample_rate: u32,
    timeline_rect: egui::Rect,
    padding: f32,
) -> egui::Rect {
    let samples_to_pixels = zoom / sample_rate as f32;
    let element_start_x = (start_samples as i64 - view_offset_samples) as f32 * samples_to_pixels;
    let element_width = if duration_samples == 0 {
        // If no explicit duration, span full visible area (legacy behavior)
        timeline_rect.width()
    } else {
        duration_samples as f32 * samples_to_pixels
    };
    
    egui::Rect::from_min_size(
        egui::pos2(timeline_rect.min.x + element_start_x, track_top + padding),
        egui::vec2(element_width, track_height - 2.0 * padding),
    )
}

/// Check if a point is within a rectangle
pub fn point_in_rect(point: egui::Pos2, rect: egui::Rect) -> bool {
    rect.contains(point)
}

/// Convert pixels to samples using zoom level
pub fn pixels_to_samples(pixels: f32, zoom: f32, sample_rate: u32) -> i64 {
    (pixels * (sample_rate as f32 / zoom)) as i64
}

/// Calculate ruler tick position
pub fn calculate_ruler_tick_x(
    time_seconds: f64,
    view_start_seconds: f64,
    zoom: f32,
    timeline_rect: egui::Rect,
) -> f32 {
    timeline_rect.min.x + ((time_seconds - view_start_seconds) * zoom as f64) as f32
}