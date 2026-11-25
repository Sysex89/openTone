//! Utility functions for time formatting and display.

/// Format sample position to time string (MM:SS.SS)
pub fn format_time(samples: u64, sample_rate: u32) -> String {
    let total_seconds = samples as f64 / sample_rate as f64;
    let minutes = (total_seconds / 60.0).floor();
    let seconds = total_seconds % 60.0;
    format!("{:02}:{:05.2}", minutes, seconds)
}

/// Format time for ruler display
pub fn format_time_ruler(time_seconds: f64) -> String {
    let minutes = (time_seconds / 60.0).floor();
    let seconds = time_seconds % 60.0;
    if minutes > 0.0 {
        format!("{}:{:02.0}", minutes, seconds)
    } else {
        format!("{:.1}", seconds)
    }
}

/// Convert samples to pixels using zoom level
pub fn samples_to_pixels(samples: i64, zoom: f32, sample_rate: u32) -> f32 {
    samples as f32 * (zoom / sample_rate as f32)
}

/// Convert seconds to pixels using zoom level
pub fn seconds_to_pixels(seconds: f64, zoom: f32) -> f32 {
    (seconds * zoom as f64) as f32
}

/// Calculate major tick interval for ruler
pub fn calculate_major_tick_interval(zoom: f32) -> f64 {
    (150.0 / zoom) as f64
}

/// Calculate minor tick interval for ruler
pub fn calculate_minor_tick_interval(major_interval: f64) -> f64 {
    major_interval / 4.0
}
