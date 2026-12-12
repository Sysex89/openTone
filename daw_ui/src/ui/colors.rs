use eframe::egui;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Generate a consistent color from a string
pub fn color_from_string(s: &str) -> egui::Color32 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    let hash = hasher.finish();

    let r = (hash >> 16) as u8;
    let g = (hash >> 8) as u8;
    let b = hash as u8;

    egui::Color32::from_rgb(
        r.saturating_add(50),
        g.saturating_add(50),
        b.saturating_add(50),
    )
}

/// Generate alternating track background colors
pub fn track_background_color(
    track_index: usize,
    theme: &crate::ui::theme::Theme,
) -> egui::Color32 {
    if track_index.is_multiple_of(2) {
        theme.track_bg_primary
    } else {
        theme.track_bg_secondary
    }
}
