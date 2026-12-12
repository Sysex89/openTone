/// Sizes and timings of the editor's layout and gestures.
#[derive(Debug, Clone)]
pub struct DawConfig {
    // Timeline constants
    pub track_height: f32,
    /// Width of the column of track headers left of the lanes.
    pub track_header_width: f32,
    pub ruler_height: f32,
    pub default_zoom: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,

    // Visual constants
    pub clip_padding: f32,
    pub element_padding: f32,
    /// How far (in pixels) a dragged clip must be pulled past its element's edge before the
    /// edge follows it; below that the clip stops at the edge.
    pub clip_magnet_px: f32,
    pub timeline_padding: f32,

    // Interaction constants
    pub double_click_time_ms: u64,
    pub drag_threshold: f32,

    // Audio constants
    pub default_sample_rate: u32,
}

impl Default for DawConfig {
    fn default() -> Self {
        Self {
            track_height: 80.0,
            track_header_width: 220.0,
            ruler_height: 45.0,
            default_zoom: 100.0,
            min_zoom: 10.0,
            max_zoom: 1000.0,
            clip_padding: 5.0,
            element_padding: 5.0,
            clip_magnet_px: 12.0,
            timeline_padding: 10.0,
            double_click_time_ms: 300,
            drag_threshold: 3.0,
            default_sample_rate: 48000,
        }
    }
}
