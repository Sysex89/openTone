use crate::layer::Layer;
use crate::cue::trigger::TriggerParameters;

/// Unique identifier for a cue
pub type CueId = u64;

/// Current playback state of a cue
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
    Stopping,  // Fading out
    Starting,  // Fading in
}

/// Represents a complete triggerable audio event
pub struct Cue {
    pub id: CueId,
    pub name: String,
    pub layers: Vec<Layer>,
    pub trigger_params: TriggerParameters,
    
    // Runtime state
    pub playback_state: PlaybackState,
    pub playhead: u64,  // Position in samples
    pub sample_rate: u32,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
    
    // Counters for generating IDs
    layer_id_counter: u64,
    element_id_counter: u64,
    clip_id_counter: u64,
}

impl Cue {
    /// Create a new cue
    pub fn new(id: CueId, name: String, sample_rate: u32) -> Self {
        Self {
            id,
            name,
            layers: Vec::new(),
            trigger_params: TriggerParameters::default(),
            playback_state: PlaybackState::Stopped,
            playhead: 0,
            sample_rate,
            loop_enabled: false,
            loop_start: 0,
            loop_end: 0,
            layer_id_counter: 0,
            element_id_counter: 0,
            clip_id_counter: 0,
        }
    }

    /// Play the cue from the beginning
    pub fn play(&mut self) {
        self.playhead = 0;
        self.playback_state = PlaybackState::Playing;
        self.reset_all_elements();
    }

    /// Resume playback from current position
    pub fn resume(&mut self) {
        if self.playback_state == PlaybackState::Paused {
            self.playback_state = PlaybackState::Playing;
        }
    }

    /// Pause playback
    pub fn pause(&mut self) {
        if self.playback_state == PlaybackState::Playing {
            self.playback_state = PlaybackState::Paused;
        }
    }

    /// Stop playback and reset
    pub fn stop(&mut self) {
        self.playback_state = PlaybackState::Stopped;
        self.playhead = 0;
        self.reset_all_elements();
    }

    /// Seek to a specific position
    pub fn seek(&mut self, position_samples: u64) {
        self.playhead = position_samples;
        for layer in &mut self.layers {
            layer.seek(position_samples);
        }
    }

    /// Reset all elements in all layers
    fn reset_all_elements(&mut self) {
        for layer in &mut self.layers {
            layer.reset();
        }
    }

    /// Generate a new layer ID
    pub fn next_layer_id(&mut self) -> u64 {
        let id = self.layer_id_counter;
        self.layer_id_counter += 1;
        id
    }

    /// Generate a new element ID
    pub fn next_element_id(&mut self) -> u64 {
        let id = self.element_id_counter;
        self.element_id_counter += 1;
        id
    }

    /// Generate a new clip ID
    pub fn next_clip_id(&mut self) -> u64 {
        let id = self.clip_id_counter;
        self.clip_id_counter += 1;
        id
    }

    /// Add a layer to the cue
    pub fn add_layer(&mut self, mut layer: Layer) {
        layer.id = self.next_layer_id();
        self.layers.push(layer);
    }

    /// Remove a layer by ID
    pub fn remove_layer(&mut self, layer_id: u64) -> Option<Layer> {
        if let Some(pos) = self.layers.iter().position(|l| l.id == layer_id) {
            Some(self.layers.remove(pos))
        } else {
            None
        }
    }

    /// Get a layer by ID
    pub fn get_layer(&self, layer_id: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == layer_id)
    }

    /// Get a mutable layer by ID
    pub fn get_layer_mut(&mut self, layer_id: u64) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == layer_id)
    }

    /// Calculate the total duration of the cue
    pub fn duration_samples(&self) -> u64 {
        self.layers
            .iter()
            .map(|layer| layer.duration_samples())
            .max()
            .unwrap_or(0)
    }

    /// Check if the cue is currently playing
    pub fn is_playing(&self) -> bool {
        self.playback_state == PlaybackState::Playing
    }

    /// Check if the cue has finished playing
    pub fn is_finished(&self) -> bool {
        let duration = self.duration_samples();
        duration > 0 && self.playhead >= duration && !self.trigger_params.loop_settings.is_looping
    }
}