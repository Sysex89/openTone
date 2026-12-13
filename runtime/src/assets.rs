//! Loading audio files: decoding WAV and Ogg Vorbis files and converting them to the
//! engine's sample rate.
//!
//! Everything here does disk IO and allocates, so none of it runs on the audio thread. Audio
//! is converted to the engine rate once, when it is loaded, so playback only reads samples.
//! [`AssetLoader::load`] blocks the calling thread; the engine handle uses [`LoadQueue`] to
//! load on background workers so large files never freeze the editor.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, Weak, mpsc};

use anyhow::{Result, anyhow};
use hound::{SampleFormat, WavReader};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// File extensions accepted by audio file pickers and folder scans.
pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &["wav", "WAV", "ogg", "OGG"];

/// Whether `ext` is an audio file extension supported by the engine (case-insensitive).
pub fn is_supported_audio_extension(ext: &OsStr) -> bool {
    ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("ogg")
}

/// Most channels a source file may have. Only the first two are played (the engine mixes in
/// stereo); the rest are dropped while decoding.
pub const MAX_SOURCE_CHANNELS: usize = 8;

/// Input chunk for the offline resampler. Larger chunks give the FFT filter more taps.
const RESAMPLER_CHUNK_FRAMES: usize = 4096;

/// Audio ready to play: de-interleaved f32 at the engine's sample rate, one channel (mono) or
/// two (stereo). Immutable and shared between clips through `Arc`.
pub struct AudioData {
    name: String,
    path: String,
    source_sample_rate: u32,
    sample_rate: u32,
    channels: Box<[Box<[f32]>]>,
}

impl AudioData {
    /// Wrap audio that is already at `sample_rate`. Takes one or two equally long channels.
    pub fn new(
        name: impl Into<String>,
        path: impl Into<String>,
        sample_rate: u32,
        channels: Vec<Vec<f32>>,
    ) -> Result<Self> {
        if sample_rate == 0 {
            return Err(anyhow!("sample rate must be non-zero"));
        }
        if channels.is_empty() || channels.len() > 2 {
            return Err(anyhow!(
                "audio must have one or two channels, got {}",
                channels.len()
            ));
        }
        if channels.iter().any(|c| c.len() != channels[0].len()) {
            return Err(anyhow!("channels have different lengths"));
        }
        Ok(Self {
            name: name.into(),
            path: path.into(),
            source_sample_rate: sample_rate,
            sample_rate,
            channels: channels.into_iter().map(Vec::into_boxed_slice).collect(),
        })
    }

    /// File name (or the name given to [`AudioData::new`]).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where the audio was loaded from; used as the clip's asset ID.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Sample rate of the samples held here (the engine rate).
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Sample rate of the file the audio came from.
    pub fn source_sample_rate(&self) -> u32 {
        self.source_sample_rate
    }

    /// Length in frames at [`AudioData::sample_rate`].
    pub fn frames(&self) -> usize {
        self.channels[0].len()
    }

    /// Number of channels held (1 or 2).
    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Bytes of sample memory held.
    pub fn memory_bytes(&self) -> usize {
        self.channels.iter().map(|c| size_of_val(&**c)).sum()
    }

    /// Samples for the left (0) or right (1) output. Mono audio returns its only channel for
    /// both.
    pub fn output_channel(&self, index: usize) -> &[f32] {
        &self.channels[index.min(self.channels.len() - 1)]
    }
}

impl std::fmt::Debug for AudioData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioData")
            .field("path", &self.path)
            .field("sample_rate", &self.sample_rate)
            .field("source_sample_rate", &self.source_sample_rate)
            .field("channels", &self.channels.len())
            .field("frames", &self.frames())
            .finish()
    }
}

/// Container/codec format of a supported audio file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Wav,
    OggVorbis,
}

/// Basic facts about an audio file, read from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioInfo {
    pub format: AudioFormat,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub is_float: bool,
    /// Length in frames (samples per channel).
    pub frames: u64,
}

/// Detect whether `path` is WAV or Ogg Vorbis by sniffing its leading magic bytes and falling
/// back to its file extension.
fn detect_format(path: &Path) -> Result<AudioFormat> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| anyhow!("Cannot open audio file ({e}): {}", path.display()))?;
    let mut magic = [0u8; 4];
    let n = file.read(&mut magic).unwrap_or(0);
    if n >= 4 {
        if &magic == b"RIFF" {
            return Ok(AudioFormat::Wav);
        }
        if &magic == b"OggS" {
            return Ok(AudioFormat::OggVorbis);
        }
    }
    match path.extension().and_then(OsStr::to_str) {
        Some(ext) if ext.eq_ignore_ascii_case("wav") => Ok(AudioFormat::Wav),
        Some(ext) if ext.eq_ignore_ascii_case("ogg") => Ok(AudioFormat::OggVorbis),
        _ => Err(anyhow!(
            "Not a readable WAV or Ogg Vorbis file: {}",
            path.display()
        )),
    }
}

/// Open a WAV file and check it is a format `load_audio` can decode.
fn open_supported_wav(path: &Path) -> Result<WavReader<std::io::BufReader<std::fs::File>>> {
    let reader = WavReader::open(path)
        .map_err(|e| anyhow!("Not a readable WAV file ({e}): {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 || channels > MAX_SOURCE_CHANNELS {
        return Err(anyhow!(
            "Unsupported channel count {channels} (1-{MAX_SOURCE_CHANNELS}) in {}",
            path.display()
        ));
    }
    if spec.sample_rate == 0 {
        return Err(anyhow!("Sample rate is zero in {}", path.display()));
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

struct OpenedOgg {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    info: AudioInfo,
}

/// Open an Ogg Vorbis file and verify it has a decodable Vorbis audio track.
fn open_supported_ogg(path: &Path) -> Result<OpenedOgg> {
    let file = std::fs::File::open(path)
        .map_err(|e| anyhow!("Cannot open Ogg file ({e}): {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| anyhow!("Not a readable Ogg Vorbis file ({e}): {}", path.display()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| anyhow!("No audio track in Ogg file: {}", path.display()))?;
    let track_id = track.id;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| anyhow!("Missing audio codec parameters in {}", path.display()))?;
    let sample_rate = audio_params.sample_rate.unwrap_or(0);
    if sample_rate == 0 {
        return Err(anyhow!("Sample rate is zero in {}", path.display()));
    }
    let channels = audio_params.channels.as_ref().map_or(0, |c| c.count());
    if channels == 0 || channels > MAX_SOURCE_CHANNELS {
        return Err(anyhow!(
            "Unsupported channel count {channels} (1-{MAX_SOURCE_CHANNELS}) in {}",
            path.display()
        ));
    }
    let frames = track.num_frames.unwrap_or(0);
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
        .map_err(|e| anyhow!("Unsupported Ogg audio codec ({e}): {}", path.display()))?;
    let info = AudioInfo {
        format: AudioFormat::OggVorbis,
        sample_rate,
        channels: channels as u16,
        bits_per_sample: 32,
        is_float: true,
        frames,
    };
    Ok(OpenedOgg {
        format,
        decoder,
        track_id,
        info,
    })
}

/// Check that `path` is a WAV or Ogg Vorbis file the engine can play, reading only its header.
pub fn probe_audio(path: &Path) -> Result<AudioInfo> {
    match detect_format(path)? {
        AudioFormat::Wav => {
            let reader = open_supported_wav(path)?;
            let spec = reader.spec();
            Ok(AudioInfo {
                format: AudioFormat::Wav,
                sample_rate: spec.sample_rate,
                channels: spec.channels,
                bits_per_sample: spec.bits_per_sample,
                is_float: spec.sample_format == SampleFormat::Float,
                frames: reader.duration() as u64,
            })
        }
        AudioFormat::OggVorbis => Ok(open_supported_ogg(path)?.info),
    }
}

/// Decode a WAV file (8/16/24/32-bit integer or 32-bit float PCM) into de-interleaved f32,
/// keeping at most the first two channels.
fn decode_wav(path: &Path) -> Result<(AudioInfo, Vec<Vec<f32>>)> {
    let mut reader = open_supported_wav(path)?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let kept = channels.min(2);
    let file_len = std::fs::metadata(path).map_or(0, |m| m.len());
    let frames = frames_to_reserve(
        reader.duration() as u64,
        file_len,
        channels,
        spec.bits_per_sample,
    );
    let mut out: Vec<Vec<f32>> = (0..kept).map(|_| Vec::with_capacity(frames)).collect();
    let mut push = |i: usize, v: f32| {
        let ch = i % channels;
        if ch < kept {
            out[ch].push(v);
        }
    };
    match spec.sample_format {
        SampleFormat::Float => {
            // A sample that is not a number (or is infinite) would poison every filter and
            // mix it reaches: read as silence.
            for (i, s) in reader.samples::<f32>().enumerate() {
                let s = s?;
                push(i, if s.is_finite() { s } else { 0.0 });
            }
        }
        SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            for (i, s) in reader.samples::<i32>().enumerate() {
                push(i, s? as f32 * scale);
            }
        }
    }
    // A truncated file can end mid-frame; keep only whole frames.
    let whole = out.iter().map(Vec::len).min().unwrap_or(0);
    out.iter_mut().for_each(|c| c.truncate(whole));
    let info = AudioInfo {
        format: AudioFormat::Wav,
        sample_rate: spec.sample_rate,
        channels: spec.channels,
        bits_per_sample: spec.bits_per_sample,
        is_float: spec.sample_format == SampleFormat::Float,
        frames: whole as u64,
    };
    Ok((info, out))
}

/// Decode an Ogg Vorbis file into de-interleaved f32, keeping at most the first two channels.
fn decode_ogg(path: &Path) -> Result<(AudioInfo, Vec<Vec<f32>>)> {
    let OpenedOgg {
        mut format,
        mut decoder,
        track_id,
        mut info,
    } = open_supported_ogg(path)?;
    let channels = info.channels as usize;
    let kept = channels.min(2);
    // Cap initial reservation against a bogus header granule count.
    let initial_cap = (info.frames as usize).min(info.sample_rate as usize * 600);
    let mut out: Vec<Vec<f32>> = (0..kept).map(|_| Vec::with_capacity(initial_cap)).collect();
    let mut interleaved: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(e) => {
                return Err(anyhow!(
                    "Error reading Ogg packet ({e}): {}",
                    path.display()
                ));
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio_buf) => {
                let sample_count = audio_buf.samples_interleaved();
                if sample_count == 0 {
                    continue;
                }
                interleaved.resize(sample_count, f32::MID);
                audio_buf.copy_to_slice_interleaved(&mut interleaved);
                for frame in interleaved.chunks_exact(channels) {
                    for (ch, &s) in frame.iter().take(kept).enumerate() {
                        out[ch].push(if s.is_finite() { s } else { 0.0 });
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => {
                return Err(anyhow!(
                    "Error decoding Ogg Vorbis ({e}): {}",
                    path.display()
                ));
            }
        }
    }

    let whole = out.iter().map(Vec::len).min().unwrap_or(0);
    out.iter_mut().for_each(|c| c.truncate(whole));
    info.frames = whole as u64;
    Ok((info, out))
}

/// Frames to make room for while decoding: as many as the header declares, but no more than
/// a file of `file_len` bytes could hold (a damaged header may declare gigabytes).
fn frames_to_reserve(declared: u64, file_len: u64, channels: usize, bits: u16) -> usize {
    let bytes_per_frame = (channels as u64 * bits.div_ceil(8) as u64).max(1);
    declared.min(file_len / bytes_per_frame) as usize
}

/// Number of frames `frames` source frames occupy at `to` Hz (rounded up, so the last
/// partial frame is kept).
pub fn converted_len(frames: u64, from: u32, to: u32) -> u64 {
    if from == to {
        return frames;
    }
    (frames as u128 * to as u128).div_ceil(from.max(1) as u128) as u64
}

/// Convert de-interleaved audio from `from` Hz to `to` Hz. Returns exactly
/// `converted_len(frames, from, to)` frames, time-aligned with the input (output frame `n` is
/// at the same instant as input frame `n * from / to`). Same-rate audio is returned untouched.
pub fn resample(channels: Vec<Vec<f32>>, from: u32, to: u32) -> Result<Vec<Vec<f32>>> {
    if from == to || channels.is_empty() {
        return Ok(channels);
    }
    if from == 0 || to == 0 {
        return Err(anyhow!("sample rate must be non-zero"));
    }
    let frames_in = channels[0].len();
    let frames_out = converted_len(frames_in as u64, from, to) as usize;
    let nch = channels.len();
    let mut resampler = Fft::<f32>::new(
        from as usize,
        to as usize,
        RESAMPLER_CHUNK_FRAMES,
        nch,
        FixedSync::Input,
    )
    .map_err(|e| anyhow!("cannot convert {from} Hz to {to} Hz: {e}"))?;
    let input = SequentialSliceOfVecs::new(&channels, nch, frames_in)
        .map_err(|e| anyhow!("resampling failed: {e}"))?;
    // `process_all` removes the filter delay, so the output is time-aligned with the input.
    let interleaved = resampler
        .process_all(&input, frames_in, None)
        .map_err(|e| anyhow!("resampling failed: {e}"))?
        .take_data();
    let mut out: Vec<Vec<f32>> = (0..nch).map(|_| Vec::with_capacity(frames_out)).collect();
    for frame in interleaved.chunks_exact(nch).take(frames_out) {
        for (o, &v) in out.iter_mut().zip(frame) {
            o.push(v);
        }
    }
    // rubato sizes its output from a floating-point ratio, which can land one frame either
    // side of the exact length.
    out.iter_mut().for_each(|o| o.resize(frames_out, 0.0));
    Ok(out)
}

/// Decode a WAV or Ogg Vorbis file and convert it to `sample_rate`.
pub fn load_audio(path: &Path, sample_rate: u32) -> Result<AudioData> {
    let (info, channels) = match detect_format(path)? {
        AudioFormat::Wav => decode_wav(path)?,
        AudioFormat::OggVorbis => decode_ogg(path)?,
    };
    let channels = resample(channels, info.sample_rate, sample_rate)
        .map_err(|e| anyhow!("{e}: {}", path.display()))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let mut data = AudioData::new(name, path.to_string_lossy(), sample_rate, channels)?;
    data.source_sample_rate = info.sample_rate;
    Ok(data)
}

/// Alias for [`load_audio`] kept for existing WAV-oriented callers.
pub fn load_wav(path: &Path, sample_rate: u32) -> Result<AudioData> {
    load_audio(path, sample_rate)
}

/// Loads audio files at one sample rate and shares the results.
///
/// Cheap to clone and safe to use from any thread. A file is decoded once while anything
/// still uses it; when the last clip using it is gone, its memory is freed and the next load
/// decodes it again.
#[derive(Clone)]
pub struct AssetLoader {
    sample_rate: u32,
    cache: Arc<Mutex<HashMap<String, Weak<AudioData>>>>,
}

impl AssetLoader {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            cache: Arc::default(),
        }
    }

    /// The rate audio is converted to.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Load `path` (blocking), or share it if it is already loaded.
    pub fn load(&self, path: &str) -> Result<Arc<AudioData>> {
        if let Some(data) = self.loaded(path) {
            return Ok(data);
        }
        let data = Arc::new(load_audio(Path::new(path), self.sample_rate)?);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // Another thread may have loaded the same file meanwhile: share one copy.
        if let Some(existing) = cache.get(path).and_then(Weak::upgrade) {
            return Ok(existing);
        }
        cache.retain(|_, w| w.strong_count() > 0);
        cache.insert(path.to_string(), Arc::downgrade(&data));
        Ok(data)
    }

    /// Load `path` (blocking) as a clip placed `element_offset_samples` into its element.
    pub fn clip(&self, path: &str, element_offset_samples: u64) -> Result<crate::element::Clip> {
        Ok(crate::element::Clip::new(
            self.load(path)?,
            element_offset_samples,
        ))
    }

    /// The audio of `path` if something already holds it in memory. Never touches the disk.
    pub fn loaded(&self, path: &str) -> Option<Arc<AudioData>> {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.get(path).and_then(Weak::upgrade)
    }
}

/// A finished background load.
pub(crate) struct LoadResult {
    pub id: u64,
    pub path: String,
    pub result: Result<Arc<AudioData>>,
}

struct LoadJob {
    id: u64,
    path: String,
}

/// Background loading on a small pool of worker threads (started on first use).
pub(crate) struct LoadQueue {
    loader: AssetLoader,
    jobs: Option<mpsc::Sender<LoadJob>>,
    results_tx: mpsc::Sender<LoadResult>,
    results: mpsc::Receiver<LoadResult>,
}

impl LoadQueue {
    pub fn new(loader: AssetLoader) -> Self {
        let (results_tx, results) = mpsc::channel();
        Self {
            loader,
            jobs: None,
            results_tx,
            results,
        }
    }

    pub fn loader(&self) -> &AssetLoader {
        &self.loader
    }

    /// Start loading `path`; the result arrives from [`LoadQueue::try_recv`] tagged with `id`.
    pub fn submit(&mut self, id: u64, path: String) {
        let jobs = self
            .jobs
            .get_or_insert_with(|| spawn_workers(self.loader.clone(), self.results_tx.clone()));
        if let Err(mpsc::SendError(job)) = jobs.send(LoadJob { id, path }) {
            // Every worker is gone (they only exit on panic); report instead of hanging.
            let _ = self.results_tx.send(LoadResult {
                id: job.id,
                path: job.path,
                result: Err(anyhow!("audio loader is not running")),
            });
        }
    }

    pub fn try_recv(&self) -> Option<LoadResult> {
        self.results.try_recv().ok()
    }
}

fn spawn_workers(loader: AssetLoader, results: mpsc::Sender<LoadResult>) -> mpsc::Sender<LoadJob> {
    let (tx, rx) = mpsc::channel::<LoadJob>();
    let rx = Arc::new(Mutex::new(rx));
    let workers = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 4);
    for i in 0..workers {
        let rx = rx.clone();
        let loader = loader.clone();
        let results = results.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("audio-loader-{i}"))
            .spawn(move || {
                loop {
                    // Hold the lock only while waiting for a job, not while loading it.
                    let job = match rx.lock().unwrap_or_else(|e| e.into_inner()).recv() {
                        Ok(job) => job,
                        Err(_) => return, // queue dropped: shut down
                    };
                    let result = loader.load(&job.path);
                    if results
                        .send(LoadResult {
                            id: job.id,
                            path: job.path,
                            result,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            });
        if let Err(e) = spawned {
            eprintln!("could not start audio loader thread: {e}");
        }
    }
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("opentone_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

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
        let dir = temp_dir("wav");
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
            let data = load_wav(&path, 44_100).unwrap();
            assert_eq!(data.channel_count(), channels as usize);
            assert_eq!(data.frames(), 3);
            assert_eq!(data.source_sample_rate(), 44_100);
            let tol = if bits == 8 { 0.02 } else { 1e-3 };
            let left = data.output_channel(0);
            assert!((left[0] - 0.5).abs() < tol, "{fmt:?}/{bits}: {}", left[0]);
            assert!((left[1] + 0.5).abs() < tol);
            if channels == 2 {
                assert!((data.output_channel(1)[0] + 0.25).abs() < tol);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn samples_that_are_not_numbers_are_read_as_silence() {
        let dir = temp_dir("wav_nan");
        let path = dir.join("nan.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        write(
            &path,
            spec,
            &[[f64::NAN, f64::INFINITY], [0.5, f64::NEG_INFINITY]],
        );
        let (_, channels) = decode_wav(&path).unwrap();
        assert_eq!(channels, [vec![0.0, 0.5], vec![0.0, 0.0]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn room_is_made_for_no_more_frames_than_the_file_holds() {
        // A header declaring 4 GB of 8-bit mono audio in a file of a kilobyte.
        assert_eq!(frames_to_reserve(u32::MAX as u64, 1024, 1, 8), 1024);
        // 24-bit stereo: six bytes a frame.
        assert_eq!(frames_to_reserve(u32::MAX as u64, 600, 2, 24), 100);
        // A header declaring less than the file holds is taken at its word.
        assert_eq!(frames_to_reserve(10, 1024, 2, 16), 10);
    }

    #[test]
    fn probe_accepts_playable_files_and_rejects_others() {
        let dir = temp_dir("probe");
        let ok = dir.join("ok.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        };
        write(&ok, spec, &[[0.1, 0.2], [0.3, 0.4]]);
        assert_eq!(
            probe_audio(&ok).unwrap(),
            AudioInfo {
                format: AudioFormat::Wav,
                sample_rate: 48_000,
                channels: 2,
                bits_per_sample: 24,
                is_float: false,
                frames: 2
            }
        );

        let not_audio = dir.join("song.mp3");
        std::fs::write(&not_audio, b"ID3\x03\x00 definitely not a wav").unwrap();
        let err = probe_audio(&not_audio).unwrap_err().to_string();
        assert!(err.contains("Not a readable WAV or Ogg Vorbis"), "{err}");
        assert!(load_audio(&not_audio, 48_000).is_err());

        assert!(probe_audio(&dir.join("missing.wav")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probes_decodes_and_resamples_ogg_vorbis() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.ogg");
        let info = probe_audio(&fixture).unwrap();
        assert_eq!(info.format, AudioFormat::OggVorbis);
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.channels, 2);
        assert!(
            info.frames > 4000,
            "expected ~4410 frames, got {}",
            info.frames
        );

        // Decode at native rate and at resampled engine rate.
        let native = load_audio(&fixture, 44_100).unwrap();
        assert_eq!(native.channel_count(), 2);
        assert_eq!(native.source_sample_rate(), 44_100);
        assert_eq!(native.sample_rate(), 44_100);
        assert_eq!(native.frames() as u64, info.frames);
        let peak = native
            .output_channel(0)
            .iter()
            .fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(
            peak > 0.5,
            "decoded sine should have non-trivial signal, peak={peak}"
        );

        let resampled = load_audio(&fixture, 48_000).unwrap();
        assert_eq!(resampled.sample_rate(), 48_000);
        assert_eq!(resampled.source_sample_rate(), 44_100);
        assert_eq!(
            resampled.frames() as u64,
            converted_len(info.frames, 44_100, 48_000)
        );
    }

    #[test]
    fn same_rate_audio_is_bit_exact() {
        let input: Vec<f32> = (0..1000)
            .map(|i| ((i * 7919) % 1000) as f32 / 1000.0)
            .collect();
        let out = resample(vec![input.clone()], 48_000, 48_000).unwrap();
        assert_eq!(out[0], input);
    }

    #[test]
    fn resampling_keeps_length_and_timing() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (22_050, 48_000),
        ] {
            let frames = 20_000usize;
            let at = 7_000usize;
            let mut impulse = vec![0.0f32; frames];
            impulse[at] = 1.0;
            let out = resample(vec![impulse], from, to).unwrap();
            assert_eq!(out[0].len() as u64, converted_len(frames as u64, from, to));
            let peak = out[0]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0;
            let expected = at as f64 * to as f64 / from as f64;
            assert!(
                (peak as f64 - expected).abs() <= 1.0,
                "{from}->{to}: impulse at {peak}, expected {expected}"
            );
        }
    }

    #[test]
    fn resampled_sine_matches_the_ideal_sine() {
        let (from, to) = (44_100u32, 48_000u32);
        for freq in [997.0f64, 12_345.0] {
            let input: Vec<f32> = (0..44_100)
                .map(|n| (2.0 * std::f64::consts::PI * freq * n as f64 / from as f64).sin() as f32)
                .collect();
            let out = resample(vec![input], from, to).unwrap();
            // Ignore the edges, where the filter sees the signal start and stop.
            let worst = out[0][2_000..44_000]
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let n = (i + 2_000) as f64;
                    let ideal = (2.0 * std::f64::consts::PI * freq * n / to as f64).sin();
                    (v as f64 - ideal).abs()
                })
                .fold(0.0, f64::max);
            assert!(worst < 2e-3, "{freq} Hz: worst error {worst}");
        }
    }

    #[test]
    fn loader_shares_loaded_audio_and_frees_unused_audio() {
        let dir = temp_dir("loader");
        let path = dir.join("a.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        write(&path, spec, &[[0.5, 0.0]; 100]);
        let path = path.to_string_lossy().into_owned();
        let loader = AssetLoader::new(48_000);
        let a = loader.load(&path).unwrap();
        let b = loader.load(&path).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "a loaded file is shared");
        let weak = Arc::downgrade(&a);
        drop((a, b));
        assert!(weak.upgrade().is_none(), "unused audio is freed");
        assert_eq!(loader.load(&path).unwrap().frames(), 100);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
