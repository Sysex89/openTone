use crate::config::DawConfig;
use crate::utils::geometry::{Pos, Rect, Vec2};
use opentone_runtime::{BankId, BankInfo, CueId, CueInfo, SessionInfo};
use std::collections::HashSet;

/// Main application state
#[derive(Debug)]
pub struct DawState {
    // Hierarchy state
    pub session: Option<SessionInfo>,
    pub banks: Vec<BankInfo>,
    pub current_bank_id: Option<BankId>,
    pub current_cue_id: Option<CueId>,

    pub imported_assets: Vec<String>,
    /// The asset list as the project file last saved or loaded holds it, to tell whether
    /// the list has unsaved changes (the engine tracks everything else).
    pub saved_assets: Vec<String>,
    /// Files taken out of the asset list since the project was started or loaded, so undo
    /// can list one again when it brings back a clip that plays it.
    pub removed_assets: Vec<String>,
    /// Relinks made since the project was started or loaded, as (old file, new file), the
    /// new file having taken the old one's place in the asset list: undo and redo swap them
    /// back as the clips go back and forth.
    pub relinked_assets: Vec<(String, String)>,
    /// The parameter values set to try out rules, as the project file last saved or loaded
    /// holds them.
    pub saved_parameter_values: std::collections::BTreeMap<String, f32>,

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

    // Configuration
    pub config: DawConfig,

    // UI state
    pub bank_browser_state: BankBrowserState,

    // Grid snapping
    pub snap_enabled: bool,
    pub snap_interval_samples: u64, // size of a grid cell in samples
    /// What snapping snaps to: the grid, or the current cue's beats or bars.
    pub snap_to: SnapTo,

    /// Asset drops waiting for the engine to create the layer/element they go into.
    pub pending_drops: Vec<PendingDrop>,
    /// Last user-facing message (saved, imported, an error), shown in the status bar for
    /// `opentone_ui::ui::status_panel::STATUS_SECONDS`.
    pub status_message: Option<String>,
    /// Elements copied or cut, to paste into any cue (of any project opened since).
    pub clipboard: Vec<crate::handlers::commands::CopiedElement>,
    /// The message on show and the UI clock's time when it appeared.
    pub status_shown: Option<(String, f64)>,
    /// Why audio output is unavailable, if it is (the engine then runs silently).
    pub audio_output_error: Option<String>,
    /// A project whose audio is being loaded on a background thread.
    pub pending_project: Option<PendingProjectLoad>,
    /// Waveform overviews of the clips' audio, by file.
    pub waveforms: crate::waveform::Waveforms,
    /// What the current cue's elements are doing in playback, by element (idle ones left
    /// out). Copied from the engine every frame.
    pub element_activity: std::collections::HashMap<u64, opentone_runtime::ElementActivity>,
    /// The shortcut list (`?`) is open.
    pub shortcuts_open: bool,
    /// An action waiting for an answer to "save changes?".
    pub unsaved_prompt: Option<GuardedAction>,
    /// The projects opened or saved most recently; none where there is nowhere to keep
    /// the list (and in tests, which must not touch the user's list).
    pub recent: Option<crate::recent::RecentProjects>,
    /// The user chose to close the window without saving; let the close through.
    pub close_confirmed: bool,
    /// The window title last set, so it is only sent when it changes.
    pub window_title: String,
    /// A connection to a running game's live link, while there is one.
    pub live: Option<crate::live_client::LiveClient>,
    /// The port the "Connect to Game" dialog offers, whether the dialog is open, and any
    /// error from the last connection attempt (shown next to Connect and cleared on retry/close).
    pub live_port: u16,
    pub connect_open: bool,
    pub live_error: Option<String>,
    /// The connected game's music, if it plays the cue on show: its playhead (at the
    /// editor's rate) and what its elements chose, by element name. Updated each frame.
    pub game_view: Option<crate::live_client::GameView>,
}

/// The bank list's rename dialogs: which is open, and the name being typed.
#[derive(Default, Debug)]
pub struct BankBrowserState {
    pub show_rename_bank_dialog: Option<BankId>,
    pub show_rename_cue_dialog: Option<(BankId, CueId)>,
    pub rename_bank_name: String,
    pub rename_cue_name: String,
}

/// An action that replaces or ends the session, so asks first if there are unsaved edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardedAction {
    NewProject,
    /// Ask for a project file and load it.
    LoadProject,
    /// Load this project file (from the recent projects).
    LoadPath(std::path::PathBuf),
    CloseWindow,
}

/// A project being loaded on a background thread; decoding its audio can take a while.
#[derive(Debug)]
pub struct PendingProjectLoad {
    /// What the status bar calls it: its file's path, or the label a host gave it.
    pub label: String,
    /// Its file, kept among the recent projects once it has loaded; `None` for a project a
    /// host handed over.
    pub file: Option<std::path::PathBuf>,
    pub result: std::sync::mpsc::Receiver<crate::project_util::ProjectLoad>,
    /// True for a bank file being imported into the current session, false for a project
    /// replacing it.
    pub import_banks: bool,
}

/// An asset dropped where no element exists yet. The engine assigns IDs, so we wait for the
/// `SessionUpdated` that contains the new layer/element and then load the clip into it.
#[derive(Debug, Clone)]
pub struct PendingDrop {
    pub bank_id: BankId,
    pub cue_id: CueId,
    pub asset_path: String,
    pub element_name: String,
    pub start_samples: u64,
    pub duration_samples: u64,
    pub stage: PendingDropStage,
}

#[derive(Debug, Clone)]
pub enum PendingDropStage {
    /// Waiting for a new layer (any layer ID not in `known_layers`).
    AwaitLayer { known_layers: Vec<u64> },
    /// Waiting for a new element on `layer_id` (any element ID not in `known_elements`).
    AwaitElement {
        layer_id: u64,
        known_elements: Vec<u64>,
    },
}

/// Viewport and zoom state
#[derive(Debug)]
pub struct ViewportState {
    pub zoom: f32, // pixels per second
    pub view_offset_samples: i64,
    /// Where the timeline was last drawn (its width is the visible span).
    pub timeline_rect: Rect,
    /// Turn the page when the playhead moves out of view.
    pub follow_playhead: bool,
    /// Draw each clip's waveform scaled to its own peak rather than at its true level.
    pub normalize_waveforms: bool,
    /// The playhead position the view last saw, to tell when it moves.
    pub last_playhead: u64,
}

/// What snapping snaps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapTo {
    /// Even steps of `snap_interval_samples`.
    Grid,
    /// The current cue's beats, or its bar lines; the grid if it has no tempo.
    Beat,
    Bar,
}

/// Snapping as set when it was made, owned so it can be used while the state is borrowed.
#[derive(Debug, Clone)]
pub struct Snapper {
    pub enabled: bool,
    pub interval: u64,
    /// The beats (or bar lines) to snap to; `None` to use the grid.
    pub beats: Option<BeatGrid>,
}

/// A cue's tempo map, to snap to its beats or bar lines.
#[derive(Debug, Clone)]
pub struct BeatGrid {
    pub tempo: Vec<opentone_runtime::TempoMarker>,
    pub sample_rate: u32,
    pub bars: bool,
}

impl BeatGrid {
    /// The beats (or bar lines) from `start` to `end`, sorted.
    pub fn points_in(&self, start: u64, end: u64) -> Vec<u64> {
        opentone_runtime::beats(&self.tempo, self.sample_rate, end)
            .into_iter()
            .filter(|b| b.position >= start && (!self.bars || b.beat == 1))
            .map(|b| b.position)
            .collect()
    }
}

impl Snapper {
    /// `pos` snapped (if snapping is on), never below 0.
    pub fn snap(&self, pos: i64) -> i64 {
        if self.enabled {
            self.snap_always(pos)
        } else {
            pos.max(0)
        }
    }

    /// `pos` snapped whether or not snapping is on (for Quantize).
    pub fn snap_always(&self, pos: i64) -> i64 {
        let Some(grid) = &self.beats else {
            return crate::utils::coordinates::snap_samples(pos, self.interval, true);
        };
        let at = pos.max(0) as u64;
        opentone_runtime::nearest_beat(&grid.tempo, grid.sample_rate, at, grid.bars).unwrap_or(at)
            as i64
    }
}

/// Selection and focus state
#[derive(Debug)]
pub struct SelectionState {
    pub selected_clip_id: Option<u64>,
    pub selected_element_id: Option<u64>,
    pub selected_element_ids: std::collections::HashSet<u64>, // For multi-selection
    pub selected_asset_id: Option<String>,
    /// A track picked by its header, for its settings in the inspector.
    pub selected_layer_id: Option<u64>,
    /// A marker or jump region of the current cue, picked on the ruler.
    pub selected_marker_id: Option<u64>,
    pub selected_jump_id: Option<u64>,
    /// A tempo marker of the current cue, picked on the ruler.
    pub selected_tempo_id: Option<u64>,
    /// Select the marker or jump region added next, once the engine reports it.
    pub select_new_mark: Option<crate::handlers::mark_drag::MarkKind>,
}

/// User interaction state
#[derive(Debug)]
pub struct InteractionState {
    pub dragging_clip: Option<ClipDragState>,
    pub dragging_element: Option<ElementDragState>,
    pub resizing_element: Option<ElementResizeState>,
    pub context_menu: Option<ContextMenuState>,
    /// A clip's gain being set by Alt+dragging it.
    pub gain_drag: Option<GainDragState>,
    /// A clip's edge (trim) or fade handle being dragged.
    pub clip_edit: Option<crate::handlers::clip_edit::ClipEditDrag>,
    /// A marker or jump region being dragged on the ruler.
    pub mark_drag: Option<crate::handlers::mark_drag::MarkDrag>,
    /// An end of the loop being dragged. While it is, no other drag starts.
    pub loop_drag: Option<crate::handlers::commands::LoopDrag>,
    /// A new loop being drawn by Shift+dragging on the ruler.
    pub loop_draw: Option<crate::handlers::commands::LoopDraw>,
}

impl InteractionState {
    /// Whether no drag is under way and no menu open: what a new gesture needs to start.
    pub fn is_idle(&self) -> bool {
        self.dragging_clip.is_none()
            && self.dragging_element.is_none()
            && self.resizing_element.is_none()
            && self.context_menu.is_none()
            && self.gain_drag.is_none()
            && self.clip_edit.is_none()
            && self.mark_drag.is_none()
            && self.loop_drag.is_none()
            && self.loop_draw.is_none()
    }
}

/// Alt+drag on a clip, setting its gain.
#[derive(Debug, Clone, Copy)]
pub struct GainDragState {
    pub clip_id: u64,
    /// Gain when the drag began, in dB.
    pub start_db: f32,
    /// Gain the drag has reached.
    pub db: f32,
    /// Gain last sent to the engine, if any yet.
    pub sent_db: Option<f32>,
}

/// Clip drag and drop state
#[derive(Debug)]
pub struct ClipDragState {
    pub clip_id: u64,
    pub offset: Vec2,
    pub lane: usize,        // Which lane the clip was in
    pub total_lanes: usize, // Total number of lanes in the element
}

/// Element drag and drop state
#[derive(Debug)]
pub struct ElementDragState {
    pub element_id: u64,
    pub offset: Vec2,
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

/// An open right-click menu: where it is and what was clicked.
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub position: Pos,
    pub target: MenuTarget,
}

/// What a right-click menu is for. Times are timeline positions in samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuTarget {
    /// Empty space on a track.
    Track {
        layer_id: u64,
        time: u64,
    },
    /// An element; the menu acts on the selection it belongs to.
    Element {
        element_id: u64,
    },
    Clip {
        clip_id: u64,
    },
    /// The time ruler above the tracks.
    Ruler {
        time: u64,
    },
    /// A marker on the ruler.
    Marker {
        marker_id: u64,
    },
    /// A jump region on the ruler.
    Jump {
        jump_id: u64,
    },
    /// A tempo marker on the ruler.
    Tempo {
        tempo_id: u64,
    },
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
            saved_assets: Vec::new(),
            removed_assets: Vec::new(),
            relinked_assets: Vec::new(),
            saved_parameter_values: Default::default(),
            playhead_position: 0,
            sample_rate,
            loop_enabled: false,
            loop_start: 0,
            loop_end: 0,
            viewport: ViewportState {
                zoom: 100.0,
                view_offset_samples: 0,
                timeline_rect: Rect::NOTHING,
                follow_playhead: true,
                normalize_waveforms: false,
                last_playhead: 0,
            },
            selection: SelectionState {
                selected_clip_id: None,
                selected_element_id: None,
                selected_element_ids: HashSet::new(),
                selected_asset_id: None,
                selected_layer_id: None,
                selected_marker_id: None,
                selected_tempo_id: None,
                selected_jump_id: None,
                select_new_mark: None,
            },
            interaction: InteractionState {
                dragging_clip: None,
                dragging_element: None,
                resizing_element: None,
                context_menu: None,
                gain_drag: None,
                clip_edit: None,
                mark_drag: None,
                loop_drag: None,
                loop_draw: None,
            },
            config: DawConfig::default(),
            bank_browser_state: BankBrowserState::default(),
            snap_enabled: true,
            snap_interval_samples: (sample_rate as f32 * 0.1) as u64, // default 100ms
            snap_to: SnapTo::Grid,
            pending_drops: Vec::new(),
            status_message: None,
            status_shown: None,
            audio_output_error: None,
            pending_project: None,
            waveforms: Default::default(),
            element_activity: Default::default(),
            shortcuts_open: false,
            unsaved_prompt: None,
            recent: None,
            clipboard: Vec::new(),
            close_confirmed: false,
            window_title: String::new(),
            live: None,
            live_port: crate::live_client::DEFAULT_PORT,
            connect_open: false,
            live_error: None,
            game_view: None,
        }
    }

    /// Update session information from the engine
    pub fn update_session(&mut self, session_info: SessionInfo) {
        self.banks = session_info.banks.clone();
        let active_cue = session_info.active_cue;
        self.session = Some(session_info);

        // Keep the UI's selection if it still points at something that exists; otherwise
        // follow the engine (startup, project load, deleted bank/cue).
        let selection_valid = match (self.current_bank(), self.current_cue_id) {
            (Some(bank), Some(cue_id)) => bank.cue_infos.iter().any(|c| c.id == cue_id),
            // An empty bank is shown; once it has cues again (an undone deletion), the one
            // the engine plays, if any.
            (Some(bank), None) => bank.cue_infos.is_empty() || active_cue.is_none(),
            (None, _) => false,
        };
        if !selection_valid {
            let shown = (self.current_bank_id, self.current_cue_id);
            self.current_bank_id = active_cue.map(|(b, _)| b);
            self.current_cue_id = active_cue.map(|(_, c)| c);
            // IDs start from 0 in every cue: what was selected or under way in the cue
            // shown before would name things of this one. (Nothing was shown before the
            // first session.)
            if shown != (None, None) && (self.current_bank_id, self.current_cue_id) != shown {
                self.clear_selection();
                self.cancel_interactions();
            }
        }
        self.sync_loop_from_current_cue();
    }

    /// Mirror the selected cue's loop settings (each cue has its own).
    pub fn sync_loop_from_current_cue(&mut self) {
        let loop_state = self
            .current_cue()
            .map(|c| (c.loop_enabled, c.loop_start, c.loop_end));
        let (enabled, start, end) = loop_state.unwrap_or((false, 0, 0));
        self.loop_enabled = enabled;
        self.loop_start = start;
        self.loop_end = end;
    }

    /// Forget the current selection and in-flight work (new/loaded project).
    pub fn reset_for_new_session(&mut self) {
        self.current_bank_id = None;
        self.current_cue_id = None;
        self.playhead_position = 0;
        // The timeline from its start, not where the last session's was scrolled to.
        self.viewport.view_offset_samples = 0;
        self.pending_drops.clear();
        self.pending_project = None;
        self.clear_selection();
        self.selection.select_new_mark = None;
        self.cancel_interactions();
        // Its dialogs name banks and cues of the session just closed.
        self.bank_browser_state = Default::default();
        // What was copied still pastes, but no longer links: its source IDs belonged to the
        // session just closed.
        for copied in &mut self.clipboard {
            copied.source = None;
        }
    }

    /// Whether the asset list differs from the one in the project file.
    pub fn assets_modified(&self) -> bool {
        self.imported_assets != self.saved_assets
    }

    /// Add or update a bank, in the bank list and in the session it mirrors.
    pub fn update_bank(&mut self, bank_info: BankInfo) {
        let lists =
            std::iter::once(&mut self.banks).chain(self.session.as_mut().map(|s| &mut s.banks));
        for banks in lists {
            if let Some(existing) = banks.iter_mut().find(|b| b.id == bank_info.id) {
                *existing = bank_info.clone();
            } else {
                banks.push(bank_info.clone());
            }
        }
    }

    /// Get the current bank
    pub fn current_bank(&self) -> Option<&BankInfo> {
        self.current_bank_id
            .and_then(|id| self.banks.iter().find(|b| b.id == id))
    }

    /// Get the current cue from the current bank
    /// The beats of the current cue's tempo map, up to a little past its last element, its
    /// loop and `at_least`.
    pub fn current_beats(&self, at_least: u64) -> Vec<opentone_runtime::Beat> {
        let Some(cue) = self.current_cue() else {
            return Vec::new();
        };
        if cue.tempo.is_empty() {
            return Vec::new();
        }
        let last = cue
            .layers
            .iter()
            .flat_map(|l| l.elements.iter())
            .map(|e| e.start_time_samples + e.duration_samples)
            .max()
            .unwrap_or(0);
        let end = last.max(cue.loop_end).max(at_least) + 60 * self.sample_rate as u64;
        opentone_runtime::beats(&cue.tempo, self.sample_rate, end)
    }

    /// How positions snap now (see [`Snapper`]).
    pub fn snapper(&self) -> Snapper {
        let tempo = self
            .current_cue()
            .map(|c| &c.tempo)
            .filter(|t| !t.is_empty());
        let beats = match (self.snap_to, tempo) {
            (SnapTo::Beat | SnapTo::Bar, Some(tempo)) => Some(BeatGrid {
                tempo: tempo.clone(),
                sample_rate: self.sample_rate,
                bars: self.snap_to == SnapTo::Bar,
            }),
            _ => None,
        };
        Snapper {
            enabled: self.snap_enabled,
            interval: self.snap_interval_samples,
            beats,
        }
    }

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
                bank.cue_infos
                    .iter()
                    .map(move |cue| (bank.id, cue.id, bank.name.clone(), cue.name.clone()))
            })
            .collect()
    }

    /// Get the currently selected asset path for display, or an empty string if none.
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

        String::new()
    }

    /// Call off every drag and close the context menu: what they act on is gone (another
    /// cue or session).
    pub fn cancel_interactions(&mut self) {
        let interaction = &mut self.interaction;
        interaction.dragging_clip = None;
        interaction.dragging_element = None;
        interaction.resizing_element = None;
        interaction.context_menu = None;
        interaction.gain_drag = None;
        interaction.clip_edit = None;
        interaction.mark_drag = None;
        interaction.loop_drag = None;
        interaction.loop_draw = None;
    }

    pub fn clear_selection(&mut self) {
        self.selection.selected_element_ids.clear();
        self.selection.selected_clip_id = None;
        self.selection.selected_element_id = None;
        self.selection.selected_asset_id = None;
        self.selection.selected_layer_id = None;
        self.selection.selected_marker_id = None;
        self.selection.selected_jump_id = None;
        self.selection.selected_tempo_id = None;
    }

    /// Select a marker of the current cue and clear other selections.
    pub fn select_marker(&mut self, marker_id: u64) {
        self.clear_selection();
        self.selection.selected_marker_id = Some(marker_id);
    }

    /// Select a tempo marker of the current cue and clear other selections.
    pub fn select_tempo(&mut self, tempo_id: u64) {
        self.clear_selection();
        self.selection.selected_tempo_id = Some(tempo_id);
    }

    /// Select a jump region of the current cue and clear other selections.
    pub fn select_jump(&mut self, jump_id: u64) {
        self.clear_selection();
        self.selection.selected_jump_id = Some(jump_id);
    }

    /// Select a clip and clear other selections
    pub fn select_clip(&mut self, clip_id: u64) {
        self.selection.selected_element_ids.clear();
        self.selection.selected_clip_id = Some(clip_id);
        self.selection.selected_element_id = None;
        self.selection.selected_asset_id = None;
        self.selection.selected_layer_id = None;
        self.selection.selected_marker_id = None;
        self.selection.selected_jump_id = None;
        self.selection.selected_tempo_id = None;
    }

    /// Make an element the primary selection and clear clip, asset and track selection.
    /// Elements multi-selected with it stay selected.
    pub fn select_element(&mut self, element_id: u64) {
        self.selection.selected_element_id = Some(element_id);
        self.selection.selected_clip_id = None;
        self.selection.selected_asset_id = None;
        self.selection.selected_layer_id = None;
        self.selection.selected_marker_id = None;
        self.selection.selected_jump_id = None;
        self.selection.selected_tempo_id = None;
    }

    /// Select a track (for its settings in the inspector) and clear other selections.
    pub fn select_layer(&mut self, layer_id: u64) {
        self.clear_selection();
        self.selection.selected_layer_id = Some(layer_id);
    }

    /// Select an asset and clear other selections
    pub fn select_asset(&mut self, asset_id: String) {
        self.clear_selection();
        self.selection.selected_asset_id = Some(asset_id);
    }

    /// The timeline's current view (scroll position, zoom) for a widget drawn in `rect`.
    pub fn timeline_view(&self, rect: Rect) -> crate::utils::coordinates::TimelineView {
        crate::utils::coordinates::TimelineView {
            rect,
            view_offset_samples: self.viewport.view_offset_samples,
            zoom: self.viewport.zoom,
            sample_rate: self.sample_rate,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use opentone_runtime::{Bank, Cue, LoadPriority, Session};

    fn info(banks: &[(u64, &[u64])], active: Option<(u64, u64)>) -> SessionInfo {
        let mut session = Session::new("s".into());
        for (bank_id, cues) in banks {
            let mut bank = Bank::new(*bank_id, format!("b{bank_id}"), LoadPriority::Essential);
            for cue_id in *cues {
                let mut cue = Cue::new(*cue_id, format!("c{cue_id}"), 48_000);
                cue.loop_enabled = *cue_id == 1;
                cue.loop_start = 10 * cue_id;
                cue.loop_end = 100 * cue_id;
                bank.add_cue(cue);
            }
            session.add_bank(bank);
        }
        let mut info = SessionInfo::from(&session);
        info.active_cue = active;
        info
    }

    #[test]
    fn adopts_engine_cue_when_nothing_selected() {
        let mut state = DawState::new(48_000);
        state.update_session(info(&[(0, &[0])], Some((0, 0))));
        assert_eq!(
            (state.current_bank_id, state.current_cue_id),
            (Some(0), Some(0))
        );
    }

    #[test]
    fn keeps_valid_selection_and_follows_engine_when_it_disappears() {
        let mut state = DawState::new(48_000);
        state.update_session(info(&[(0, &[0, 1])], Some((0, 0))));
        state.select_cue(0, 1);
        state.update_session(info(&[(0, &[0, 1])], Some((0, 0))));
        assert_eq!(
            state.current_cue_id,
            Some(1),
            "a valid UI selection is kept"
        );
        state.update_session(info(&[(0, &[0])], Some((0, 0))));
        assert_eq!(
            state.current_cue_id,
            Some(0),
            "deleted cue falls back to the engine's cue"
        );
    }

    #[test]
    fn loop_settings_follow_the_selected_cue() {
        let mut state = DawState::new(48_000);
        state.update_session(info(&[(0, &[0, 1])], Some((0, 1))));
        assert!(state.loop_enabled);
        assert_eq!((state.loop_start, state.loop_end), (10, 100));
        state.select_cue(0, 0);
        state.sync_loop_from_current_cue();
        assert!(
            !state.loop_enabled,
            "switching to a cue without a loop turns the loop off"
        );
    }

    #[test]
    fn picking_an_asset_drops_the_ruler_and_track_selections() {
        let mut state = DawState::new(48_000);
        state.select_marker(3);
        state.selection.selected_layer_id = Some(1);
        state.select_asset("/a.wav".into());
        assert_eq!(state.selection.selected_marker_id, None);
        assert_eq!(state.selection.selected_layer_id, None);
        assert_eq!(state.selection.selected_asset_id.as_deref(), Some("/a.wav"));
    }

    #[test]
    fn a_new_session_leaves_no_drag_or_dialog_behind() {
        let mut state = DawState::new(48_000);
        state.interaction.mark_drag = Some(crate::handlers::mark_drag::MarkDrag::Marker {
            id: 0,
            name: "m".into(),
            from: 0,
            sent: None,
        });
        state.selection.select_new_mark = Some(crate::handlers::mark_drag::MarkKind::Marker);
        state.bank_browser_state.show_rename_bank_dialog = Some(0);
        state.bank_browser_state.show_rename_cue_dialog = Some((0, 0));
        state.reset_for_new_session();
        assert!(state.interaction.mark_drag.is_none());
        assert!(state.selection.select_new_mark.is_none());
        let dialogs = &state.bank_browser_state;
        assert!(dialogs.show_rename_bank_dialog.is_none());
        assert!(dialogs.show_rename_cue_dialog.is_none());
    }
}
