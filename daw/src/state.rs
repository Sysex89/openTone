use std::collections::{HashMap, HashSet};
use eframe::egui;
use runtime::{SessionInfo, BankInfo, CueInfo, LayerInfo, BankId, CueId};
use crate::config::{DawConfig, Theme};
use crate::ui::bank_browser::BankBrowserState;

/// Main application state
#[derive(Debug)]
pub struct DawState {
    // Hierarchy state
    pub session: Option<SessionInfo>,
    pub banks: Vec<BankInfo>,
    pub current_bank_id: Option<BankId>,
    pub current_cue_id: Option<CueId>,

    pub imported_assets: Vec<String>,

    // Playback state
    pub playhead_position: u64,
    pub sample_rate: u32,
    // Looping
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
    
    // View state
    pub viewport: ViewportState,
    
    // Selection state
    pub selection: SelectionState,
    
    // Interaction state
    pub interaction: InteractionState,
    
    // Audio feedback
    pub clip_volumes: HashMap<u64, f32>,
    
    // Configuration
    pub config: DawConfig,
    pub theme: Theme,

    // UI state
    pub bank_browser_state: BankBrowserState,

    // Grid snapping
    pub snap_enabled: bool,
    pub snap_interval_samples: u64, // size of a grid cell in samples
}

/// Viewport and zoom state
#[derive(Debug)]
pub struct ViewportState {
    pub zoom: f32, // pixels per second
    pub view_offset_samples: i64,
}

/// Selection and focus state
#[derive(Debug)]
pub struct SelectionState {
    pub selected_clip_id: Option<u64>,
    pub selected_element_id: Option<u64>,
    pub selected_element_ids: std::collections::HashSet<u64>, // For multi-selection
    pub selected_asset_id: Option<String>,
}

/// User interaction state
#[derive(Debug)]
pub struct InteractionState {
    pub dragging_clip: Option<ClipDragState>,
    pub dragging_element: Option<ElementDragState>,
    pub resizing_element: Option<ElementResizeState>,
    pub context_menu: Option<ContextMenuState>,
}

/// Clip drag and drop state
#[derive(Debug)]
pub struct ClipDragState {
    pub clip_id: u64,
    pub offset: egui::Vec2,
    pub lane: usize,        // Which lane the clip was in
    pub total_lanes: usize, // Total number of lanes in the element
}

/// Element drag and drop state
#[derive(Debug)]
pub struct ElementDragState {
    pub element_id: u64,
    pub offset: egui::Vec2,
    pub original_layer_id: u64,
}

/// Element resize state
#[derive(Debug)]
pub struct ElementResizeState {
    pub element_id: u64,
    pub edge: crate::utils::coordinates::ElementEdge,
    pub original_start_samples: u64,
    pub original_duration_samples: u64,
}

/// Context menu state
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub position: egui::Pos2,
    pub track_index: usize,
}

impl DawState {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            // Initialize hierarchy state
            session: None,
            banks: Vec::new(),
            current_bank_id: None,
            current_cue_id: None,

            imported_assets: Vec::new(),
            playhead_position: 0,
            sample_rate,
            loop_enabled: false,
            loop_start: 0,
            loop_end: 0,
            viewport: ViewportState {
                zoom: 100.0,
                view_offset_samples: 0,
            },
            selection: SelectionState {
                selected_clip_id: None,
                selected_element_id: None,
                selected_element_ids: HashSet::new(),
                selected_asset_id: None,
            },
            interaction: InteractionState {
                dragging_clip: None,
                dragging_element: None,
                resizing_element: None,
                context_menu: None,
            },
            clip_volumes: HashMap::new(),
            config: DawConfig::default(),
            theme: Theme::default(),
            bank_browser_state: BankBrowserState::default(),
            snap_enabled: true,
            snap_interval_samples: (sample_rate as f32 * 0.1) as u64, // default 100ms
        }
    }

    /// Update session information from the engine
    pub fn update_session(&mut self, session_info: SessionInfo) {
        // Capture selected ids before overwriting session
        let current_bank_id = self.current_bank_id;
        let current_cue_id = self.current_cue_id;
        // Update banks & session
        let banks_clone = session_info.banks.clone();
        self.banks = banks_clone;
        self.session = Some(session_info);
        // Pull loop info after new session set
        if let (Some(bid), Some(cid)) = (current_bank_id, current_cue_id) {
            if let Some(bank) = self.banks.iter().find(|b| b.id == bid) {
                if let Some(cue) = bank.cue_infos.iter().find(|c| c.id == cid) {
                    if cue.loop_enabled {
                        self.loop_enabled = cue.loop_enabled;
                        self.loop_start = cue.loop_start;
                        self.loop_end = cue.loop_end;
                    }
                }
            }
        }
    }

    /// Add or update a bank
    pub fn update_bank(&mut self, bank_info: BankInfo) {
        if let Some(existing) = self.banks.iter_mut().find(|b| b.id == bank_info.id) {
            *existing = bank_info;
        } else {
            self.banks.push(bank_info);
        }
    }

    /// Get the current bank
    pub fn current_bank(&self) -> Option<&BankInfo> {
        self.current_bank_id.and_then(|id| self.banks.iter().find(|b| b.id == id))
    }

    /// Get the current cue from the current bank
    pub fn current_cue(&self) -> Option<&CueInfo> {
        let bank = self.current_bank()?;
        let cue_id = self.current_cue_id?;
        bank.cue_infos.iter().find(|c| c.id == cue_id)
    }

    /// Set the current bank and cue
    pub fn select_cue(&mut self, bank_id: BankId, cue_id: CueId) {
        self.current_bank_id = Some(bank_id);
        self.current_cue_id = Some(cue_id);
    }

    /// List all available cues in all banks
    pub fn available_cues(&self) -> Vec<(BankId, CueId, String, String)> {
        self.banks
            .iter()
            .flat_map(|bank| {
                bank.cue_infos.iter().map(move |cue| {
                    (bank.id, cue.id, bank.name.clone(), cue.name.clone())
                })
            })
            .collect()
    }

    /// Get the currently selected asset path for display
    pub fn get_selected_path(&self) -> String {
        if let Some(asset_id) = &self.selection.selected_asset_id {
            return asset_id.clone();
        }
        
        if let Some(clip_id) = self.selection.selected_clip_id {
            // Look for the clip in the current cue
            if let Some(current_cue) = self.current_cue() {
                for layer in &current_cue.layers {
                    for element in &layer.elements {
                        if let Some(clip) = element.clips.iter().find(|c| c.id == clip_id) {
                            return clip.asset_id.clone();
                        }
                    }
                }
            }
        }
        
        "No clip selected".to_string()
    }
    
    /// Clear all selections
    pub fn clear_selection(&mut self) {
        self.selection.selected_clip_id = None;
        self.selection.selected_element_id = None;
        self.selection.selected_asset_id = None;
    }
    
    /// Select a clip and clear other selections
    pub fn select_clip(&mut self, clip_id: u64) {
        self.selection.selected_clip_id = Some(clip_id);
        self.selection.selected_element_id = None;
        self.selection.selected_asset_id = None;
    }
    
    /// Select an element and clear other selections
    pub fn select_element(&mut self, element_id: u64) {
        self.selection.selected_element_id = Some(element_id);
        self.selection.selected_clip_id = None;
        self.selection.selected_asset_id = None;
    }
    
    /// Select an asset and clear other selections
    pub fn select_asset(&mut self, asset_id: String) {
        self.selection.selected_asset_id = Some(asset_id);
        self.selection.selected_clip_id = None;
        self.selection.selected_element_id = None;
    }

    /// Swap the active UI theme at runtime
    pub fn set_theme(&mut self, new_theme: crate::config::Theme) {
        self.theme = new_theme;
    }
}