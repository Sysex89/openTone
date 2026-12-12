//! Utility functions for time formatting and display.

/// Format sample position to time string (MM:SS.SS)
pub fn format_time(samples: u64, sample_rate: u32) -> String {
    // Rounded to what is shown before splitting, so 59.999 s reads 01:00.00, not 00:60.00.
    let hundredths = (samples as f64 / sample_rate.max(1) as f64 * 100.0).round() as u64;
    let (minutes, hundredths) = (hundredths / 6000, hundredths % 6000);
    format!("{:02}:{:05.2}", minutes, hundredths as f64 / 100.0)
}

/// Format time for ruler display
pub fn format_time_ruler(time_seconds: f64) -> String {
    // Rounded to what is shown before splitting, so a minute never reads as 60 seconds.
    if (time_seconds * 10.0).round() < 600.0 {
        format!("{:.1}", time_seconds)
    } else {
        let whole = time_seconds.round() as u64;
        format!("{}:{:02}", whole / 60, whole % 60)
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

/// The ruler's labelled ticks at `zoom` pixels a second: their spacing in seconds, the
/// shortest round one at least 100 px wide, and how many minor steps each spacing holds.
/// Round spacings put every label on the time it names.
pub fn ruler_ticks(zoom: f32) -> (f64, u32) {
    const STEPS: &[(f64, u32)] = &[
        (0.1, 5),
        (0.2, 4),
        (0.5, 5),
        (1.0, 4),
        (2.0, 4),
        (5.0, 5),
        (10.0, 5),
        (15.0, 3),
        (30.0, 3),
        (60.0, 4),
        (120.0, 4),
        (300.0, 5),
        (600.0, 5),
    ];
    let zoom = zoom.max(f32::MIN_POSITIVE) as f64;
    STEPS
        .iter()
        .copied()
        .find(|(seconds, _)| seconds * zoom >= 100.0)
        .unwrap_or(STEPS[STEPS.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_never_shows_as_sixty_seconds() {
        assert_eq!(format_time(48_000 * 60 - 1, 48_000), "01:00.00");
        assert_eq!(format_time(48_000 * 61 + 24_000, 48_000), "01:01.50");
        assert_eq!(format_time_ruler(59.97), "1:00");
        assert_eq!(format_time_ruler(119.6), "2:00");
        assert_eq!(format_time_ruler(12.34), "12.3");
        assert_eq!(format_time_ruler(75.0), "1:15");
    }

    #[test]
    fn ruler_labels_fall_on_round_times_at_least_100_px_apart() {
        for zoom in [10.0, 37.0, 100.0, 110.0, 123.0, 500.0, 1000.0] {
            let (major, minors) = ruler_ticks(zoom);
            assert!(major * zoom as f64 >= 100.0, "at {zoom}: {major}");
            // A tenth of a second divides every spacing, so labels (shown to a tenth) are exact.
            let tenths = major * 10.0;
            assert!((tenths - tenths.round()).abs() < 1e-9, "at {zoom}: {major}");
            assert!(minors >= 3);
        }
        assert_eq!(ruler_ticks(110.0), (1.0, 4));
    }
}
