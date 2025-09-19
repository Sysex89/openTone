/// Application configuration and constants
#[derive(Debug, Clone)]
pub struct DawConfig {
    // Timeline constants
    pub track_height: f32,
    pub ruler_height: f32,
    pub default_zoom: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    
    // Visual constants
    pub clip_padding: f32,
    pub element_padding: f32,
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
            ruler_height: 25.0,
            default_zoom: 100.0,
            min_zoom: 10.0,
            max_zoom: 1000.0,
            clip_padding: 5.0,
            element_padding: 5.0,
            timeline_padding: 10.0,
            double_click_time_ms: 300,
            drag_threshold: 3.0,
            default_sample_rate: 48000,
        }
    }
}

/// UI Colors and themes
#[derive(Debug)]
pub struct Theme {
    pub track_bg_primary: egui::Color32,
    pub track_bg_secondary: egui::Color32,
    pub track_separator: egui::Color32,
    pub element_bg: egui::Color32,
    pub element_bg_selected: egui::Color32,
    pub clip_bg: egui::Color32,
    pub clip_bg_selected: egui::Color32,
    pub playhead: egui::Color32,
    pub ruler_text: egui::Color32,
    pub ruler_lines: egui::Color32,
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
            track_separator: egui::Color32::from_rgb(128, 128, 128),   // dark shadow line
            element_bg: egui::Color32::from_rgb(214, 211, 206),        // window face (#D6D3CE)
            element_bg_selected: egui::Color32::from_rgb(0, 0, 128),   // classic navy selection
            clip_bg: egui::Color32::from_rgb(0, 128, 128),             // teal accent (Win95 logo color)
            clip_bg_selected: egui::Color32::from_rgb(0, 0, 160),      // deeper blue
            playhead: egui::Color32::from_rgb(200, 0, 0),              // red for visibility
            ruler_text: egui::Color32::from_rgb(0, 0, 0),              // black text
            ruler_lines: egui::Color32::from_rgb(110, 110, 110),       // subtle darker tick lines
        }
    }
}