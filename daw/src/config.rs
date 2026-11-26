/// Application configuration and constants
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

/// UI Colors and themes
#[derive(Debug, Clone)]
pub struct Theme {
    pub track_bg_primary: egui::Color32,
    pub track_bg_secondary: egui::Color32,
    pub track_separator: egui::Color32,
    pub element_bg: egui::Color32,
    pub element_bg_selected: egui::Color32,
    pub element_text_selected: egui::Color32,
    pub element_bg_multi: egui::Color32,
    pub clip_bg: egui::Color32,
    pub clip_bg_selected: egui::Color32,
    pub playhead: egui::Color32,
    pub ruler_text: egui::Color32,
    pub ruler_lines: egui::Color32,
    // New semantic colors for centralized usage
    pub timeline_bg: egui::Color32,
    pub dnd_hover_overlay: egui::Color32,
    pub element_name_text: egui::Color32,
    pub element_type_text: egui::Color32,
    pub stack_indicator_text: egui::Color32,
    pub lane_divider: egui::Color32,
    pub clip_text: egui::Color32,
    /// The waveform drawn inside a clip, over its fill.
    pub clip_waveform: egui::Color32,
    /// Fill of a clip whose audio file is missing.
    pub clip_missing_bg: egui::Color32,
    /// Outline of the clips an element is choosing in playback.
    pub clip_playing_stroke: egui::Color32,
    /// An element's pass number.
    pub pass_text: egui::Color32,
    pub clip_stroke: egui::Color32,
    pub clip_dragging_stroke: egui::Color32,
    pub cue_indicator_text: egui::Color32,
    pub empty_cue_bg: egui::Color32,
    pub empty_cue_text: egui::Color32,
    /// Markers on the ruler, and their lines down through the lanes.
    pub marker: egui::Color32,
    pub marker_line: egui::Color32,
    /// Jump regions on the ruler.
    pub jump_region: egui::Color32,
    /// What is selected on the ruler.
    pub mark_selected: egui::Color32,
}

impl Default for Theme {
    fn default() -> Self {
        // Default to Windows 95 style palette
        Self::windows95()
    }
}

impl Theme {
    /// Classic Windows 95 inspired palette (medium-light greys with blue selection)
    pub fn windows95() -> Self {
        Self {
            track_bg_primary: egui::Color32::from_rgb(195, 195, 195), // slightly lighter
            track_bg_secondary: egui::Color32::from_rgb(185, 185, 185),
            track_separator: egui::Color32::from_rgb(128, 128, 128), // dark shadow line
            element_bg: egui::Color32::from_rgb(214, 211, 206),      // window face (#D6D3CE)
            element_bg_selected: egui::Color32::from_rgb(0, 0, 128), // classic navy selection
            element_text_selected: egui::Color32::from_rgb(255, 255, 255),
            element_bg_multi: egui::Color32::from_rgb(170, 170, 180), // subtle multi-select
            clip_bg: egui::Color32::from_rgb(0, 128, 128), // teal accent (Win95 logo color)
            clip_bg_selected: egui::Color32::from_rgb(0, 0, 160), // deeper blue
            playhead: egui::Color32::from_rgb(200, 0, 0),  // red for visibility
            ruler_text: egui::Color32::from_rgb(0, 0, 0),  // black text
            ruler_lines: egui::Color32::from_rgb(110, 110, 110), // subtle darker tick lines
            timeline_bg: egui::Color32::from_rgb(180, 180, 180), // base workspace grey
            dnd_hover_overlay: egui::Color32::from_rgba_unmultiplied(80, 100, 80, 128),
            element_name_text: egui::Color32::from_rgb(32, 32, 32),
            element_type_text: egui::Color32::from_rgb(60, 60, 60),
            stack_indicator_text: egui::Color32::from_rgb(100, 100, 60),
            lane_divider: egui::Color32::from_rgb(140, 140, 140),
            clip_text: egui::Color32::from_rgb(255, 255, 255),
            clip_waveform: egui::Color32::from_rgba_unmultiplied(255, 255, 255, 150),
            clip_playing_stroke: egui::Color32::from_rgb(255, 200, 0),
            clip_missing_bg: egui::Color32::from_rgb(140, 30, 30),
            pass_text: egui::Color32::from_rgb(120, 40, 0),
            clip_stroke: egui::Color32::from_rgb(0, 0, 0),
            clip_dragging_stroke: egui::Color32::from_rgb(255, 255, 255),
            cue_indicator_text: egui::Color32::from_rgb(50, 50, 50),
            empty_cue_bg: egui::Color32::from_rgb(170, 170, 170),
            empty_cue_text: egui::Color32::from_rgb(70, 70, 70),
            marker: egui::Color32::from_rgb(150, 60, 0),
            marker_line: egui::Color32::from_rgba_unmultiplied(150, 60, 0, 70),
            jump_region: egui::Color32::from_rgb(0, 110, 90),
            mark_selected: egui::Color32::from_rgb(0, 0, 160),
        }
    }
}
