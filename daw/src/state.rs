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

    // Legacy compatibility - keeping for now during transition
    pub tracks: Vec<LayerInfo>,
    pub imported_assets: Vec<String>,

    // Playback state
    pub playhead_position: u64,
    pub sample_rate: u32,
    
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

            // Legacy state for backward compatibility
            tracks: vec![LayerInfo { id: 0, elements: Vec::new(), name: "Track 1".to_string(), mute: false, pan: 0.0, solo: false, volume: 1.0 }],
            imported_assets: Vec::new(),
            playhead_position: 0,
            sample_rate,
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
        }
    }

    /// Update session information from the engine
    pub fn update_session(&mut self, session_info: SessionInfo) {
        // Update the banks list with the full bank information
        self.banks = session_info.banks.clone();
        self.session = Some(session_info);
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
            for track in &self.tracks {
                for element in &track.elements {
                    if let Some(clip) = element.clips.iter().find(|c| c.id == clip_id) {
                        return clip.asset_id.clone();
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
}