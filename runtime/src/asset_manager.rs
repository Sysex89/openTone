use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use hound::{SampleFormat, WavReader};

use crate::element::element::MAX_CLIP_CHANNELS;
use crate::sound::{SoundFormat, SoundSource};

pub type AssetId = String;

/// Data for a sound clip that can be shared between multiple `SoundClip` instances.
/// This includes the original audio metadata and the de-interleaved f32 resampler input.
#[derive(Clone)]
pub struct SharedClipData {
    pub source: SoundSource,
    pub resampler_input: Vec<Vec<f32>>,
}

/// Manages loading and caching of audio assets.
///
/// Loading does disk IO and allocates, so it must never run on the audio thread. The
/// `AudioEngineHandle` owns one and builds clips before handing them to the engine.
#[derive(Default)]
pub struct AssetManager {
    cache: HashMap<AssetId, Arc<SharedClipData>>,
}

impl AssetManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gets a sound from the cache or loads it from disk if it's not present.
    pub fn get_or_load(&mut self, asset_id: &str) -> Result<Arc<SharedClipData>> {
        if let Some(data) = self.cache.get(asset_id) {
            return Ok(data.clone());
        }
        let shared = Arc::new(load_wav(Path::new(asset_id))?);
        self.cache.insert(asset_id.to_string(), shared.clone());
        Ok(shared)
    }

    /// Drop cached assets (e.g. when a new project is loaded). Clips that still use an
    /// asset keep it alive through their own `Arc`.
    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// Decode a WAV file (8/16/24/32-bit integer or 32-bit float PCM) into de-interleaved f32.
pub fn load_wav(path: &Path) -> Result<SharedClipData> {
    let mut reader = WavReader::open(path).map_err(|e| anyhow!("Failed to open WAV {}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 || channels > MAX_CLIP_CHANNELS {
        return Err(anyhow!("Unsupported channel count {channels} in {}", path.display()));
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            let bits = spec.bits_per_sample;
            if !(1..=32).contains(&bits) {
                return Err(anyhow!("Unsupported bit depth {bits} in {}", path.display()));
            }
            let scale = 1.0 / (1u64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let frames = interleaved.len() / channels;
    let mut deinterleaved = vec![Vec::with_capacity(frames); channels];
    for frame in interleaved.chunks_exact(channels) {
        for (ch, &sample) in frame.iter().enumerate() {
            deinterleaved[ch].push(sample);
        }
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let source = SoundSource::new(
        name,
        SoundFormat { sample_rate: spec.sample_rate, channels: spec.channels, bits_per_sample: spec.bits_per_sample },
        true,
        path.to_string_lossy().into_owned(),
        frames as u64,
        Vec::new(),
    );
    Ok(SharedClipData { source, resampler_input: deinterleaved })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};

    fn write(path: &Path, spec: WavSpec, frames: &[[f64; 2]]) {
        let mut w = WavWriter::create(path, spec).unwrap();
        for frame in frames {
            for &v in &frame[..spec.channels as usize] {
                match (spec.sample_format, spec.bits_per_sample) {
                    (SampleFormat::Float, _) => w.write_sample(v as f32).unwrap(),
                    (SampleFormat::Int, 8) => w.write_sample((v * 127.0) as i8).unwrap(),
                    (SampleFormat::Int, 16) => w.write_sample((v * 32767.0) as i16).unwrap(),
                    (SampleFormat::Int, bits) => w.write_sample((v * ((1i64 << (bits - 1)) - 1) as f64) as i32).unwrap(),
                }
            }
        }
        w.finalize().unwrap();
    }

    #[test]
    fn decodes_common_wav_formats() {
        let dir = std::env::temp_dir().join(format!("regxis_wav_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frames = [[0.5, -0.25], [-0.5, 0.25], [0.0, 0.0]];
        let cases = [
            (SampleFormat::Int, 8, 2),
            (SampleFormat::Int, 16, 2),
            (SampleFormat::Int, 24, 2),
            (SampleFormat::Int, 32, 1),
            (SampleFormat::Float, 32, 2),
        ];
        for (fmt, bits, channels) in cases {
            let path = dir.join(format!("t_{bits}_{channels}_{fmt:?}.wav"));
            let spec = WavSpec { channels, sample_rate: 44_100, bits_per_sample: bits, sample_format: fmt };
            write(&path, spec, &frames);
            let data = load_wav(&path).unwrap();
            assert_eq!(data.resampler_input.len(), channels as usize);
            assert_eq!(data.resampler_input[0].len(), 3);
            assert_eq!(data.source.get_format().sample_rate, 44_100);
            let tol = if bits == 8 { 0.02 } else { 1e-3 };
            assert!((data.resampler_input[0][0] - 0.5).abs() < tol, "{fmt:?}/{bits}: {}", data.resampler_input[0][0]);
            assert!((data.resampler_input[0][1] + 0.5).abs() < tol);
            if channels == 2 {
                assert!((data.resampler_input[1][0] + 0.25).abs() < tol);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
