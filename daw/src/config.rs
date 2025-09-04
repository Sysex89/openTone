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
        Self {
            track_bg_primary: egui::Color32::from_gray(50),
            track_bg_secondary: egui::Color32::from_gray(60),
            track_separator: egui::Color32::from_gray(40),
            element_bg: egui::Color32::from_rgb(80, 70, 80),
            element_bg_selected: egui::Color32::from_rgb(100, 90, 95),
            clip_bg: egui::Color32::from_rgb(80, 80, 120),
            clip_bg_selected: egui::Color32::from_rgb(100, 100, 150),
            playhead: egui::Color32::RED,
            ruler_text: egui::Color32::from_gray(150),
            ruler_lines: egui::Color32::from_gray(120),
        }
    }
}