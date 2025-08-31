use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Result};

use crate::sound::SoundSource;

pub type AssetId = String;

/// Data for a sound clip that can be shared between multiple `SoundClip` instances.
/// This includes the original audio data and the pre-calculated input for the resampler.
#[derive(Clone)]
pub struct SharedClipData {
    pub source: SoundSource,
    pub resampler_input: Vec<Vec<f32>>,
}

/// Manages loading and caching of audio assets.
pub struct AssetManager {
    cache: HashMap<AssetId, Arc<SharedClipData>>,
}

impl AssetManager {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
        }
    }

    /// Gets a sound from the cache or loads it from disk if it's not present.
    pub fn get_or_load(&mut self, asset_id: &AssetId) -> Result<Arc<SharedClipData>> {
        if let Some(data) = self.cache.get(asset_id) {
            return Ok(data.clone());
        }

        let path = Path::new(asset_id);
        let mut source = SoundSource::from_wav(path)
            .map_err(|e| anyhow!("Failed to load WAV file: {}", e))?;

        source.load().map_err(|e| anyhow!("Failed to load samples: {}", e))?;

        let resampler_input = if let Some(samples_i16) = source.get_samples() {
            let num_channels = source.get_format().channels as usize;
            let mut interleaved_f32: Vec<f32> = samples_i16.iter().map(|&s| s as f32 / 32768.0).collect();
            
            // De-interleave
            let mut deinterleaved = vec![Vec::with_capacity(interleaved_f32.len() / num_channels); num_channels];
            for (i, sample) in interleaved_f32.iter().enumerate() {
                deinterleaved[i % num_channels].push(*sample);
            }
            deinterleaved
        } else {
            return Err(anyhow!("Samples not loaded after explicit load call"));
        };

        let shared_data = Arc::new(SharedClipData {
            source,
            resampler_input,
        });

        self.cache.insert(asset_id.clone(), shared_data.clone());
        Ok(shared_data)
    }
}
