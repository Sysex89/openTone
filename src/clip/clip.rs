use std::sync::Arc;
use crate::asset_manager::{AssetId, SharedClipData};
use crate::clip::resampler::ClipResampler;

/// Unique identifier for a clip
pub type ClipId = u64;

/// Current state of a clip
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClipState {
    Idle,
    Playing,
    Finished,
}

/// A single audio clip instance
pub struct Clip {
    pub id: ClipId,
    pub element_id: u64,
    pub asset_id: AssetId,
    pub shared_data: Arc<SharedClipData>,
    
    /// Position of clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    
    /// Clip-specific volume and pitch adjustments
    pub volume: f32,
    pub pitch: f32,
    
    /// Fade in/out settings
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
    
    /// Resampler for this clip
    pub resampler: ClipResampler,
    
    /// Current playback state
    pub state: ClipState,
}

impl Clip {
    /// Create a new clip
    pub fn new(
        id: ClipId,
        element_id: u64,
        asset_id: AssetId,
        shared_data: Arc<SharedClipData>,
        element_offset_samples: u64,
        target_sample_rate: u32,
    ) -> Result<Self, String> {
        let source_rate = shared_data.source.get_format().sample_rate;
        let channels = shared_data.source.get_format().channels as usize;
        
        let resampler = ClipResampler::new(
            source_rate,
            target_sample_rate,
            channels,
        )?;
        
        Ok(Self {
            id,
            element_id,
            asset_id,
            shared_data,
            element_offset_samples,
            volume: 1.0,
            pitch: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            resampler,
            state: ClipState::Idle,
        })
    }
    
    /// Reset the clip to its initial state
    pub fn reset(&mut self) {
        self.resampler.reset();
        self.state = ClipState::Idle;
    }
    
    /// Check if clip should be playing at the given element-relative position
    pub fn should_play(&self, element_position: u64) -> bool {
        if element_position < self.element_offset_samples {
            return false;
        }
        
        let clip_position = element_position - self.element_offset_samples;
        let clip_length = self.duration_samples();
        
        clip_position < clip_length
    }
    
    /// Get the duration of the clip in output samples
    pub fn duration_samples(&self) -> u64 {
        let input_len = self.shared_data.resampler_input
            .get(0)
            .map_or(0, |ch| ch.len());
        
        let ratio = self.resampler.ratio();
        (input_len as f64 / ratio).ceil() as u64
    }
    
    /// Apply fade envelope to a sample
    pub fn apply_fade(&self, sample: f32, position_in_clip: u64) -> f32 {
        let mut gain = 1.0;
        
        // Apply fade in
        if self.fade_in_samples > 0 && position_in_clip < self.fade_in_samples {
            gain *= position_in_clip as f32 / self.fade_in_samples as f32;
        }
        
        // Apply fade out
        let duration = self.duration_samples();
        if self.fade_out_samples > 0 && duration > 0 {
            let fade_out_start = duration.saturating_sub(self.fade_out_samples);
            if position_in_clip >= fade_out_start {
                let fade_progress = (position_in_clip - fade_out_start) as f32 
                    / self.fade_out_samples as f32;
                gain *= 1.0 - fade_progress;
            }
        }
        
        sample * gain * self.volume
    }
    
    /// Seek to a specific position within the clip
    pub fn seek(&mut self, position_samples: u64) {
        // Convert output position to input position
        let input_position = (position_samples as f64 * self.resampler.ratio()) as usize;
        self.resampler.set_input_position(input_position);
        
        if position_samples >= self.duration_samples() {
            self.state = ClipState::Finished;
        } else {
            self.state = ClipState::Playing;
        }
    }
}

/// Information about a clip for UI rendering
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub id: ClipId,
    pub element_id: u64,
    pub asset_id: String,
    pub name: String,
    /// Start position of the clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    pub length_samples: u64,
    pub volume: f32,
    pub pitch: f32,
}