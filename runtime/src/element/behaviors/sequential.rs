use crate::element::behaviors::{ElementBehavior, PlaybackContext};

/// Plays clips in sequential order
pub struct SequentialBehavior {
    current_index: usize,
    clip_count: usize,
}

impl SequentialBehavior {
    pub fn new(clip_count: usize) -> Self {
        Self {
            current_index: 0,
            clip_count,
        }
    }
    
    pub fn set_clip_count(&mut self, count: usize) {
        self.clip_count = count;
        if self.current_index >= count && count > 0 {
            self.current_index = count - 1;
        }
    }
}

impl ElementBehavior for SequentialBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        if self.clip_count == 0 || !context.is_within_bounds() {
            return Vec::new();
        }
        
        // Check if we've advanced to a new loop
        let current_loop = context.current_loop();
        if current_loop > context.loop_count {
            self.on_loop();
        }
        
        vec![self.current_index]
    }
    
    fn on_loop(&mut self) {
        if self.clip_count > 0 {
            self.current_index = (self.current_index + 1) % self.clip_count;
        }
    }
    
    fn reset(&mut self) {
        self.current_index = 0;
    }
    
    fn name(&self) -> &'static str {
        "Sequential"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            current_index: self.current_index,
            clip_count: self.clip_count,
        })
    }
}

/// Round-robin is just sequential with a different name
pub struct RoundRobinBehavior {
    sequential: SequentialBehavior,
}

impl RoundRobinBehavior {
    pub fn new(clip_count: usize) -> Self {
        Self {
            sequential: SequentialBehavior::new(clip_count),
        }
    }
}

impl ElementBehavior for RoundRobinBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        self.sequential.get_active_clips(context)
    }
    
    fn on_loop(&mut self) {
        self.sequential.on_loop()
    }
    
    fn reset(&mut self) {
        self.sequential.reset()
    }
    
    fn name(&self) -> &'static str {
        "Round Robin"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            sequential: SequentialBehavior {
                current_index: self.sequential.current_index,
                clip_count: self.sequential.clip_count,
            }
        })
    }
}