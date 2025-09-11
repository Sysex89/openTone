use crate::element::behaviors::{ElementBehavior, PlaybackContext};

/// Crossfade behavior for smooth transitions between clips
pub struct CrossfadeBehavior {
    fade_type: CrossfadeType,
    fade_duration_samples: u64,
    loop_duration_samples: u64,
}

#[derive(Clone, Debug)]
pub enum CrossfadeType {
    /// Linear crossfade between all clips
    Linear,
    /// Sine wave modulation for smoother transitions
    Sine,
    /// Custom curve defined by control points
    Custom(Vec<(f32, f32)>), // (position, value) pairs
}

impl CrossfadeBehavior {
    pub fn new(fade_duration_samples: u64, loop_duration_samples: u64) -> Self {
        Self {
            fade_type: CrossfadeType::Linear,
            fade_duration_samples,
            loop_duration_samples,
        }
    }
    
    pub fn set_fade_type(&mut self, fade_type: CrossfadeType) {
        self.fade_type = fade_type;
    }
    
    /// Calculate blend weights for each clip at the current position
    pub fn calculate_weights(&self, position: u64, clip_count: usize) -> Vec<f32> {
        if clip_count == 0 {
            return Vec::new();
        }
        
        if clip_count == 1 {
            return vec![1.0];
        }
        
        let mut weights = vec![0.0; clip_count];
        let position_in_loop = position % self.loop_duration_samples;
        let progress = position_in_loop as f32 / self.loop_duration_samples as f32;
        
        match &self.fade_type {
            CrossfadeType::Linear => {
                // Simple linear crossfade between adjacent clips
                let clip_duration = 1.0 / clip_count as f32;
                let current_clip_float = progress / clip_duration;
                let current_clip = current_clip_float as usize;
                let next_clip = (current_clip + 1) % clip_count;
                let fade_progress = current_clip_float.fract();
                
                if current_clip < clip_count {
                    weights[current_clip] = 1.0 - fade_progress;
                }
                if next_clip < clip_count {
                    weights[next_clip] = fade_progress;
                }
            }
            CrossfadeType::Sine => {
                // Sine wave modulation for smoother transitions
                let phase = progress * std::f32::consts::PI * 2.0;
                for i in 0..clip_count {
                    let clip_phase = phase + (i as f32 * std::f32::consts::PI * 2.0 / clip_count as f32);
                    weights[i] = (clip_phase.sin() + 1.0) / 2.0;
                }
                
                // Normalize weights
                let sum: f32 = weights.iter().sum();
                if sum > 0.0 {
                    for weight in &mut weights {
                        *weight /= sum;
                    }
                }
            }
            CrossfadeType::Custom(points) => {
                // Custom curve interpolation
                // This is a simplified implementation
                // In production, you'd want proper curve interpolation
                if !points.is_empty() {
                    let mut value = points[0].1;
                    for window in points.windows(2) {
                        if progress >= window[0].0 && progress <= window[1].0 {
                            let t = (progress - window[0].0) / (window[1].0 - window[0].0);
                            value = window[0].1 * (1.0 - t) + window[1].1 * t;
                            break;
                        }
                    }
                    
                    // Apply the value to distribute across clips
                    let clip_index = (value * clip_count as f32) as usize;
                    if clip_index < clip_count {
                        weights[clip_index] = 1.0;
                    }
                }
            }
        }
        
        weights
    }
}

impl ElementBehavior for CrossfadeBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        if !context.is_within_bounds() {
            return Vec::new();
        }
        
        // For crossfade, we return all clips and let the mixer handle the weights
        // In practice, you might want to only return clips with non-zero weights
        let position = context.position_in_element();
        let clip_count = 4; // This should come from the element somehow
        let weights = self.calculate_weights(position, clip_count);
        
        // Return indices of clips with non-zero weights
        weights.iter()
            .enumerate()
            .filter(|(_, weight)| **weight > 0.01) // Threshold for audibility
            .map(|(index, _)| index)
            .collect()
    }
    
    fn on_loop(&mut self) {
        // Crossfade continues smoothly through loops
    }
    
    fn reset(&mut self) {
        // Nothing to reset for crossfade
    }
    
    fn name(&self) -> &'static str {
        "Crossfade"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            fade_type: self.fade_type.clone(),
            fade_duration_samples: self.fade_duration_samples,
            loop_duration_samples: self.loop_duration_samples,
        })
    }
}