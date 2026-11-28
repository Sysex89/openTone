//! The editor's colours: one fixed palette, after Windows 95 (medium-light greys, navy
//! selection). It is the UI's alone; the editor's state does not hold it.

use eframe::egui::Color32;
use std::sync::LazyLock;

/// The palette the editor draws with.
pub fn theme() -> &'static Theme {
    static THEME: LazyLock<Theme> = LazyLock::new(Theme::windows95);
    &THEME
}

/// What each part of the editor is drawn in.
#[derive(Debug, Clone)]
pub struct Theme {
    pub track_bg_primary: Color32,
    pub track_bg_secondary: Color32,
    pub track_separator: Color32,
    pub element_bg: Color32,
    pub element_bg_selected: Color32,
    pub element_text_selected: Color32,
    pub element_bg_multi: Color32,
    pub clip_bg: Color32,
    pub clip_bg_selected: Color32,
    pub playhead: Color32,
    pub ruler_text: Color32,
    pub ruler_lines: Color32,
    // New semantic colors for centralized usage
    pub timeline_bg: Color32,
    pub dnd_hover_overlay: Color32,
    pub element_name_text: Color32,
    pub element_type_text: Color32,
    pub stack_indicator_text: Color32,
    pub lane_divider: Color32,
    pub clip_text: Color32,
    /// The waveform drawn inside a clip, over its fill.
    pub clip_waveform: Color32,
    /// Fill of a clip whose audio file is missing.
    pub clip_missing_bg: Color32,
    /// Outline of the clips an element is choosing in playback.
    pub clip_playing_stroke: Color32,
    /// An element's pass number.
    pub pass_text: Color32,
    pub clip_stroke: Color32,
    pub clip_dragging_stroke: Color32,
    pub cue_indicator_text: Color32,
    pub empty_cue_bg: Color32,
    pub empty_cue_text: Color32,
    /// Markers on the ruler, and their lines down through the lanes.
    pub marker: Color32,
    pub marker_line: Color32,
    /// Jump regions on the ruler.
    pub jump_region: Color32,
    /// What is selected on the ruler.
    pub mark_selected: Color32,
}

impl Theme {
    /// Classic Windows 95 inspired palette (medium-light greys with blue selection)
    pub fn windows95() -> Self {
        Self {
            track_bg_primary: Color32::from_rgb(195, 195, 195), // slightly lighter
            track_bg_secondary: Color32::from_rgb(185, 185, 185),
            track_separator: Color32::from_rgb(128, 128, 128), // dark shadow line
            element_bg: Color32::from_rgb(214, 211, 206),      // window face (#D6D3CE)
            element_bg_selected: Color32::from_rgb(0, 0, 128), // classic navy selection
            element_text_selected: Color32::from_rgb(255, 255, 255),
            element_bg_multi: Color32::from_rgb(170, 170, 180), // subtle multi-select
            clip_bg: Color32::from_rgb(0, 128, 128),            // teal accent (Win95 logo color)
            clip_bg_selected: Color32::from_rgb(0, 0, 160),     // deeper blue
            playhead: Color32::from_rgb(200, 0, 0),             // red for visibility
            ruler_text: Color32::from_rgb(0, 0, 0),             // black text
            ruler_lines: Color32::from_rgb(110, 110, 110),      // subtle darker tick lines
            timeline_bg: Color32::from_rgb(180, 180, 180),      // base workspace grey
            dnd_hover_overlay: Color32::from_rgba_unmultiplied(80, 100, 80, 128),
            element_name_text: Color32::from_rgb(32, 32, 32),
            element_type_text: Color32::from_rgb(60, 60, 60),
            stack_indicator_text: Color32::from_rgb(100, 100, 60),
            lane_divider: Color32::from_rgb(140, 140, 140),
            clip_text: Color32::from_rgb(255, 255, 255),
            clip_waveform: Color32::from_rgba_unmultiplied(255, 255, 255, 150),
            clip_playing_stroke: Color32::from_rgb(255, 200, 0),
            clip_missing_bg: Color32::from_rgb(140, 30, 30),
            pass_text: Color32::from_rgb(120, 40, 0),
            clip_stroke: Color32::from_rgb(0, 0, 0),
            clip_dragging_stroke: Color32::from_rgb(255, 255, 255),
            cue_indicator_text: Color32::from_rgb(50, 50, 50),
            empty_cue_bg: Color32::from_rgb(170, 170, 170),
            empty_cue_text: Color32::from_rgb(70, 70, 70),
            marker: Color32::from_rgb(150, 60, 0),
            marker_line: Color32::from_rgba_unmultiplied(150, 60, 0, 70),
            jump_region: Color32::from_rgb(0, 110, 90),
            mark_selected: Color32::from_rgb(0, 0, 160),
        }
    }
}
