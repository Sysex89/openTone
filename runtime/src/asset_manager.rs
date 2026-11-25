use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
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

/// Basic facts about a WAV file, read from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub is_float: bool,
    /// Length in frames (samples per channel).
    pub frames: u64,
}

/// Open a WAV file and check it is a format `load_wav` can decode.
fn open_supported_wav(path: &Path) -> Result<WavReader<std::io::BufReader<std::fs::File>>> {
    let reader = WavReader::open(path)
        .map_err(|e| anyhow!("Not a readable WAV file ({e}): {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 || channels > MAX_CLIP_CHANNELS {
        return Err(anyhow!(
            "Unsupported channel count {channels} (1-{MAX_CLIP_CHANNELS}) in {}",
            path.display()
        ));
    }
    let bits = spec.bits_per_sample;
    let supported = match spec.sample_format {
        SampleFormat::Float => bits == 32,
        SampleFormat::Int => (1..=32).contains(&bits),
    };
    if !supported {
        let kind = if spec.sample_format == SampleFormat::Float {
            "float"
        } else {
            "integer"
        };
        return Err(anyhow!(
            "Unsupported sample format ({bits}-bit {kind}) in {}",
            path.display()
        ));
    }
    Ok(reader)
}

/// Check that `path` is a WAV file the engine can play, reading only its header.
pub fn probe_wav(path: &Path) -> Result<WavInfo> {
    let reader = open_supported_wav(path)?;
    let spec = reader.spec();
    Ok(WavInfo {
        sample_rate: spec.sample_rate,
        channels: spec.channels,
        bits_per_sample: spec.bits_per_sample,
        is_float: spec.sample_format == SampleFormat::Float,
        frames: reader.duration() as u64,
    })
}

/// Decode a WAV file (8/16/24/32-bit integer or 32-bit float PCM) into de-interleaved f32.
pub fn load_wav(path: &Path) -> Result<SharedClipData> {
    let mut reader = open_supported_wav(path)?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let frames = interleaved.len() / channels;
    let mut deinterleaved: Vec<Vec<f32>> =
        (0..channels).map(|_| Vec::with_capacity(frames)).collect();
    for frame in interleaved.chunks_exact(channels) {
        for (ch, &sample) in frame.iter().enumerate() {
            deinterleaved[ch].push(sample);
        }
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let source = SoundSource::new(
        name,
        SoundFormat {
            sample_rate: spec.sample_rate,
            channels: spec.channels,
            bits_per_sample: spec.bits_per_sample,
        },
        true,
        path.to_string_lossy().into_owned(),
        frames as u64,
        Vec::new(),
    );
    Ok(SharedClipData {
        source,
        resampler_input: deinterleaved,
    })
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
                    (SampleFormat::Int, bits) => w
                        .write_sample((v * ((1i64 << (bits - 1)) - 1) as f64) as i32)
                        .unwrap(),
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
            let spec = WavSpec {
                channels,
                sample_rate: 44_100,
                bits_per_sample: bits,
                sample_format: fmt,
            };
            write(&path, spec, &frames);
            let data = load_wav(&path).unwrap();
            assert_eq!(data.resampler_input.len(), channels as usize);
            assert_eq!(data.resampler_input[0].len(), 3);
            assert_eq!(data.source.get_format().sample_rate, 44_100);
            let tol = if bits == 8 { 0.02 } else { 1e-3 };
            assert!(
                (data.resampler_input[0][0] - 0.5).abs() < tol,
                "{fmt:?}/{bits}: {}",
                data.resampler_input[0][0]
            );
            assert!((data.resampler_input[0][1] + 0.5).abs() < tol);
            if channels == 2 {
                assert!((data.resampler_input[1][0] + 0.25).abs() < tol);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_accepts_playable_files_and_rejects_others() {
        let dir = std::env::temp_dir().join(format!("regxis_probe_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let ok = dir.join("ok.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        };
        write(&ok, spec, &[[0.1, 0.2], [0.3, 0.4]]);
        assert_eq!(
            probe_wav(&ok).unwrap(),
            WavInfo {
                sample_rate: 48_000,
                channels: 2,
                bits_per_sample: 24,
                is_float: false,
                frames: 2
            }
        );

        let not_wav = dir.join("song.mp3");
        std::fs::write(&not_wav, b"ID3\x03\x00 definitely not a wav").unwrap();
        let err = probe_wav(&not_wav).unwrap_err().to_string();
        assert!(err.contains("Not a readable WAV"), "{err}");
        assert!(load_wav(&not_wav).is_err());

        assert!(probe_wav(&dir.join("missing.wav")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
