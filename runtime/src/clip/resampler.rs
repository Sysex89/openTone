use rubato::{Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType};

/// Handles resampling for a clip
pub struct ClipResampler {
    resampler: SincFixedIn<f32>,
    resampled_buffer: Vec<Vec<f32>>,
    input_frames_consumed: usize,
    output_frames_consumed: usize,
    source_rate: u32,
    target_rate: u32,
}

impl ClipResampler {
    /// Create a new resampler for a clip
    pub fn new(source_rate: u32, target_rate: u32, channels: usize) -> Result<Self, String> {
        let resampler = SincFixedIn::<f32>::new(
            target_rate as f64 / source_rate as f64,
            2.0,
            SincInterpolationParameters {
                sinc_len: 256,
                f_cutoff: 0.95,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 256,
                window: rubato::WindowFunction::BlackmanHarris2,
            },
            1024,
            channels,
        ).map_err(|e| format!("Failed to create resampler: {}", e))?;
        
        Ok(Self {
            resampler,
            resampled_buffer: Vec::new(),
            input_frames_consumed: 0,
            output_frames_consumed: 0,
            source_rate,
            target_rate,
        })
    }
    
    /// Reset the resampler state
    pub fn reset(&mut self) {
        self.input_frames_consumed = 0;
        self.output_frames_consumed = 0;
        self.resampled_buffer.clear();
        // Note: rubato resamplers don't have a reset method, 
        // so we might need to recreate it for a true reset
    }
    
    /// Set the input position for seeking
    pub fn set_input_position(&mut self, position: usize) {
        self.input_frames_consumed = position;
        self.output_frames_consumed = 0;
        self.resampled_buffer.clear();
    }
    
    /// Get the resampling ratio
    pub fn ratio(&self) -> f64 {
        self.source_rate as f64 / self.target_rate as f64
    }
    
    /// Process audio through the resampler
    pub fn process(
        &mut self,
        input: &[Vec<f32>],
        output: &mut [Vec<f32>],
        frames_to_process: usize,
    ) -> Result<usize, String> {
        // First, use any buffered samples
        let mut frames_written = 0;
        
        if !self.resampled_buffer.is_empty() {
            let buffered_frames = self.resampled_buffer[0].len() - self.output_frames_consumed;
            let frames_to_copy = frames_to_process.min(buffered_frames);
            
            for ch in 0..output.len() {
                let source_ch = if self.resampled_buffer.len() == 1 { 0 } else { ch };
                for i in 0..frames_to_copy {
                    output[ch][frames_written + i] = 
                        self.resampled_buffer[source_ch][self.output_frames_consumed + i];
                }
            }
            
            self.output_frames_consumed += frames_to_copy;
            frames_written += frames_to_copy;
            
            // Clear buffer if fully consumed
            if self.output_frames_consumed >= self.resampled_buffer[0].len() {
                self.resampled_buffer.clear();
                self.output_frames_consumed = 0;
            }
        }
        
        // If we still need more frames, run the resampler
        if frames_written < frames_to_process {
            let input_slices: Vec<&[f32]> = input.iter()
                .map(|ch| {
                    if self.input_frames_consumed < ch.len() {
                        &ch[self.input_frames_consumed..]
                    } else {
                        &[]
                    }
                })
                .collect();
            
            let frames_available = input_slices.get(0).map_or(0, |s| s.len());
            let frames_needed = self.resampler.input_frames_next();
            
            if frames_available >= frames_needed {
                // Allocate temporary output buffer
                let max_output = self.resampler.output_frames_max();
                let mut temp_output = vec![vec![0.0; max_output]; output.len()];
                
                let (consumed, produced) = self.resampler
                    .process_into_buffer(&input_slices, &mut temp_output, None)
                    .map_err(|e| format!("Resampling failed: {}", e))?;
                
                self.input_frames_consumed += consumed;
                
                // Copy what we need to output
                let frames_to_copy = (frames_to_process - frames_written).min(produced);
                for ch in 0..output.len() {
                    let source_ch = if temp_output.len() == 1 { 0 } else { ch };
                    for i in 0..frames_to_copy {
                        output[ch][frames_written + i] = temp_output[source_ch][i];
                    }
                }
                frames_written += frames_to_copy;
                
                // Buffer any excess
                if produced > frames_to_copy {
                    self.resampled_buffer = temp_output;
                    for ch in &mut self.resampled_buffer {
                        ch.truncate(produced);
                    }
                    self.output_frames_consumed = frames_to_copy;
                }
            }
        }
        
        Ok(frames_written)
    }
    
    /// Check if resampling is complete
    pub fn is_complete(&self, input_length: usize) -> bool {
        self.input_frames_consumed >= input_length && self.resampled_buffer.is_empty()
    }
}