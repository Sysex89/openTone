/// Context for element playback decisions
pub struct PlaybackContext {
    pub playhead: u64,
    pub element_start: u64,
    pub element_duration: u64,
    pub loop_count: u32,
    pub game_parameters: std::collections::HashMap<String, f32>,
    pub game_states: std::collections::HashMap<String, String>,
}

impl PlaybackContext {
    /// Check if we're within the element's bounds
    pub fn is_within_bounds(&self) -> bool {
        let element_end = self.element_start + self.element_duration;
        self.playhead >= self.element_start && self.playhead < element_end
    }
    
    /// Calculate position within element
    pub fn position_in_element(&self) -> u64 {
        if self.playhead >= self.element_start {
            self.playhead - self.element_start
        } else {
            0
        }
    }
    
    /// Calculate current loop iteration
    pub fn current_loop(&self) -> u32 {
        if self.element_duration > 0 {
            let position = self.position_in_element();
            (position / self.element_duration) as u32
        } else {
            0
        }
    }
}

/// Trait for element playback behaviors
pub trait ElementBehavior: Send + Sync {
    /// Get the indices of clips that should be playing
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize>;
    
    /// Called when the element loops
    fn on_loop(&mut self);
    
    /// Reset the behavior state
    fn reset(&mut self);
    
    /// Get a descriptive name for this behavior
    fn name(&self) -> &'static str;
    
    /// Clone the behavior (for duplication)
    fn clone_box(&self) -> Box<dyn ElementBehavior>;
}

/// Result of clip selection with optional blend weights
pub struct ClipSelection {
    pub index: usize,
    pub weight: f32, // 1.0 for normal playback, 0.0-1.0 for crossfades
}

impl ClipSelection {
    pub fn single(index: usize) -> Self {
        Self { index, weight: 1.0 }
    }
    
    pub fn weighted(index: usize, weight: f32) -> Self {
        Self { index, weight }
    }
}