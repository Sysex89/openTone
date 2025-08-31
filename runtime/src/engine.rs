use crate::sound::SoundSource;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{HeapConsumer, HeapProducer};
use rubato::{Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType};
use std::collections::HashMap;
use std::sync::Arc;
use anyhow;


/// A unique identifier for a loaded sound asset.
type AssetId = String;

/// Data that can be shared between multiple clips using the same audio source.
struct SharedClipData {
    source: SoundSource,
    // The de-interleaved f32 samples, ready for the resampler. This is calculated once and shared.
    resampler_input: Vec<Vec<f32>>,
}

/// Manages loading and storing of shared audio data.
struct AssetManager {
    assets: HashMap<AssetId, Arc<SharedClipData>>,
}

impl AssetManager {
    fn new() -> Self {
        Self { assets: HashMap::new() }
    }

    fn get_or_load(&mut self, asset_id: &AssetId) -> Result<Arc<SharedClipData>, anyhow::Error> {
        if let Some(data) = self.assets.get(asset_id) {
            return Ok(data.clone());
        }

        let mut source = SoundSource::from_wav(asset_id).map_err(|e| anyhow::anyhow!(e))?;
        source.load().map_err(|e| anyhow::anyhow!(e))?;

        let source_channels = source.get_format().channels as usize;
        let samples_i16 = source.get_samples().ok_or_else(|| anyhow::anyhow!("Failed to get samples"))?;
        let samples_f32: Vec<f32> = samples_i16.iter().map(|&s| s as f32 / i16::MAX as f32).collect();

        let mut resampler_input = Vec::with_capacity(source_channels);
        for i in 0..source_channels {
            resampler_input.push(
                samples_f32
                    .iter()
                    .skip(i)
                    .step_by(source_channels)
                    .cloned()
                    .collect(),
            );
        }

        let shared_data = Arc::new(SharedClipData { source, resampler_input });
        self.assets.insert(asset_id.clone(), shared_data.clone());
        Ok(shared_data)
    }
}

/// Messages sent from the UI thread to the audio engine.
#[derive(Debug)]
pub enum EngineMessage {
    Play,
    Pause,
    Stop,
    LoadSound { track_id: u64, asset_id: AssetId },
    AddTrack,
    MoveClip {
        clip_id: u64,
        new_start_samples: u64,
        new_track_id: u64, // Added to support moving between tracks
    },
    Seek(u64),
    DeleteClip(u64),
}

/// A simplified representation of a SoundClip for the UI.
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub id: u64,
    pub track_id: u64, // Which track this clip belongs to
    pub name: String,
    pub start_time_samples: u64,
    pub length_samples: u64,
}

#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub id: u64,
    pub clips: Vec<ClipInfo>,
}

/// Events sent from the audio engine back to the UI thread.
#[derive(Debug, Clone)]
pub enum UIEvent {
    UpdatePlayhead(u64),
    TimelineUpdated(Vec<TrackInfo>),
    VolumeUpdate {
        master: f32,
        clips: HashMap<u64, f32>,
        tracks: HashMap<u64, f32>, // Add track-level volumes
    },
}

/// A sound clip on the timeline, holding the sound data and its resampler.
struct SoundClip {
    id: u64,
    track_id: u64,
    asset_id: AssetId,
    shared_data: Arc<SharedClipData>,
    start_time_samples: u64,
    // Each clip has its own resampler to convert its audio to the engine's sample rate.
    resampler: SincFixedIn<f32>,
    // A buffer to hold resampled audio that hasn't been sent to the output yet.
    // This is crucial for handling the boundaries between processing blocks correctly.
    resampled_buffer: Vec<Vec<f32>>,
    // Keep track of how many input frames have been consumed by the resampler.
    input_frames_consumed: usize,
    // Keep track of how many frames from the `resampled_buffer` have been played.
    output_frames_consumed: usize,
}

/// The main audio engine.
/// This will run on a dedicated real-time audio thread.
pub struct AudioEngine {
    receiver: HeapConsumer<EngineMessage>,
    sender: HeapProducer<UIEvent>,
    asset_manager: AssetManager,
    timeline: Timeline,
}

/// Represents a single track in the project.
struct Track {
    id: u64,
    clips: Vec<SoundClip>,
    // Future: Add track-specific properties like volume, pan, name, etc.
}

/// Represents the project's timeline, containing all audio data and playback state.
struct Timeline {
    tracks: Vec<Track>,
    track_id_counter: u64,
    clip_id_counter: u64,
    playhead: u64, // Position in samples
    is_playing: bool,
    sample_rate: u32,
}

impl AudioEngine {
    pub fn new(
        receiver: HeapConsumer<EngineMessage>,
        sender: HeapProducer<UIEvent>,
        sample_rate: u32,
    ) -> Self {
        Self {
            receiver,
            sender,
            asset_manager: AssetManager::new(),
            timeline: Timeline {
                tracks: vec![Track { id: 0, clips: Vec::new() }], // Start with one track
                track_id_counter: 1,
                clip_id_counter: 0,
                playhead: 0,
                is_playing: false,
                sample_rate,
            },
        }
    }

    pub fn run(mut self) {
        let host = cpal::default_host();
        let device = host.default_output_device().expect("no output device available");
        let config = device.default_output_config().expect("no default output config");

        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                &config.into(),
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    self.process_block(data);
                },
                |err| eprintln!("an error occurred on stream: {}", err),
                None,
            ),
            _ => panic!("Unsupported sample format for audio engine."),
        }
        .unwrap();

        stream.play().unwrap();

        // Park the thread to keep the audio stream alive.
        std::thread::park();
    }

    /// This is the heart of the audio engine. It's called repeatedly by the audio hardware.
    fn process_block(&mut self, data: &mut [f32]) {
        // First, handle any incoming messages from the UI thread.
        let mut needs_clip_update = false;
        while let Some(message) = self.receiver.pop() {
            match message {
                EngineMessage::Play => self.timeline.is_playing = true,
                EngineMessage::Pause => self.timeline.is_playing = false,
                EngineMessage::Stop => {
                    self.timeline.is_playing = false;
                    self.timeline.playhead = 0;
                    for track in self.timeline.tracks.iter_mut() {
                        for clip in track.clips.iter_mut() {
                            clip.input_frames_consumed = 0;
                            clip.output_frames_consumed = 0;
                            clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::AddTrack => {
                    let new_id = self.timeline.track_id_counter;
                    self.timeline.tracks.push(Track { id: new_id, clips: Vec::new() });
                    self.timeline.track_id_counter += 1;
                    needs_clip_update = true;
                }
                EngineMessage::LoadSound { track_id, asset_id } => {
                    match self.asset_manager.get_or_load(&asset_id) {
                        Ok(shared_data) => {
                            let source_rate = shared_data.source.get_format().sample_rate;
                            let target_rate = self.timeline.sample_rate;
                            let source_channels = shared_data.source.get_format().channels as usize;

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
                                source_channels,
                            ).unwrap();

                            let start_time_samples = self.timeline.playhead;
                            let new_id = self.timeline.clip_id_counter;
                            self.timeline.clip_id_counter += 1;

                            if let Some(track) = self.timeline.tracks.iter_mut().find(|t| t.id == track_id) {
                                track.clips.push(SoundClip {
                                    id: new_id,
                                    track_id,
                                    asset_id: asset_id.clone(),
                                    shared_data,
                                    start_time_samples,
                                    resampler,
                                    resampled_buffer: Vec::new(),
                                    input_frames_consumed: 0,
                                    output_frames_consumed: 0,
                                });
                            }
                            needs_clip_update = true;
                        }
                        Err(e) => {
                            eprintln!("Error loading sound: {}", e);
                        }
                    }
                }
                EngineMessage::MoveClip { clip_id, new_start_samples, new_track_id } => {
                    let mut clip_to_move = None;
                    // Find and remove the clip from its old track
                    for track in self.timeline.tracks.iter_mut() {
                        if let Some(index) = track.clips.iter().position(|c| c.id == clip_id) {
                            clip_to_move = Some(track.clips.remove(index));
                            break;
                        }
                    }

                    // Add the clip to its new track
                    if let Some(mut clip) = clip_to_move {
                        if let Some(new_track) = self.timeline.tracks.iter_mut().find(|t| t.id == new_track_id) {
                            clip.start_time_samples = new_start_samples;
                            clip.track_id = new_track_id;
                            new_track.clips.push(clip);
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::Seek(position) => {
                    self.timeline.playhead = position;
                    for track in self.timeline.tracks.iter_mut() {
                        for clip in track.clips.iter_mut() {
                            // Reset transient state for all clips
                            clip.output_frames_consumed = 0;
                            clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());

                            let source_rate = clip.shared_data.source.get_format().sample_rate;
                            let target_rate = self.timeline.sample_rate;
                            let ratio = target_rate as f64 / source_rate as f64;
                            
                            let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());

                            if position < clip.start_time_samples {
                                // Playhead is before this clip starts. Reset its consumption.
                                clip.input_frames_consumed = 0;
                            } else {
                                // Playhead is within or after this clip.
                                let position_within_clip_output = position - clip.start_time_samples;
                                
                                // Convert the output sample position to an input sample position.
                                let position_within_clip_input = (position_within_clip_output as f64 / ratio).round() as usize;

                                // Clamp to the total length of the clip's source audio.
                                clip.input_frames_consumed = std::cmp::min(position_within_clip_input, clip_input_len);
                            }
                        }
                    }
                    // Send an update to the UI so the playhead visually updates immediately
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(self.timeline.playhead));
                }
                EngineMessage::DeleteClip(clip_id) => {
                    for track in self.timeline.tracks.iter_mut() {
                        track.clips.retain(|c| c.id != clip_id);
                    }
                    needs_clip_update = true;
                }
            }
        }

        if needs_clip_update {
            self.send_clips_update();
        }

        // Zero out the buffer to start with silence.
        for sample in data.iter_mut() {
            *sample = 0.0;
        }

        if !self.timeline.is_playing {
            // If not playing, send zero volume and return.
            let _ = self.sender.push(UIEvent::VolumeUpdate {
                master: 0.0,
                clips: HashMap::new(),
                tracks: HashMap::new(),
            });
            return; // Not playing, so we just output silence.
        }

        let output_channels = 2; // Assuming stereo output for the engine
        let frames_to_process = data.len() / output_channels;
        let block_start_time = self.timeline.playhead;
        let block_end_time = block_start_time + frames_to_process as u64;

        let mut clip_volumes = HashMap::new();
        let mut track_volumes = HashMap::new();

        // Mix audio from all tracks and clips
        for track in self.timeline.tracks.iter_mut() {
            let mut track_sum_sq = 0.0;
            let mut track_samples_count = 0;

            for clip in track.clips.iter_mut() {
                let mut clip_sum_sq = 0.0;
                let mut clip_samples_count = 0;

                let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                if clip.input_frames_consumed >= clip_input_len && clip.resampled_buffer.is_empty() {
                    continue; // Clip has been fully consumed.
                }

                // Determine the clip's time range in output samples.
                let ratio = clip.shared_data.source.get_format().sample_rate as f64 / self.timeline.sample_rate as f64;
                let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                let clip_start_time = clip.start_time_samples;
                let clip_end_time = clip_start_time + clip_output_len;

                // Skip clip if it's not in the current block's time range at all.
                if clip_start_time >= block_end_time || clip_end_time <= block_start_time {
                    continue;
                }

                // This buffer must be allocated inside the loop, as its required size
                // depends on the state of the individual clip's resampler.
                let max_frames = clip.resampler.output_frames_max();
                let mut temp_resampler_output = vec![vec![0.0; max_frames]; output_channels];

                // --- The rest of the logic is similar, but now it must account for offsets ---

                // Calculate how many frames into the output buffer we should start writing.
                let offset_in_block = if clip_start_time > block_start_time {
                    (clip_start_time - block_start_time) as usize
                } else {
                    0
                };

                // Calculate how many frames we need to generate for this clip in this block.
                let frames_to_generate = frames_to_process - offset_in_block;
                if frames_to_generate == 0 {
                    continue;
                }

                let mut frames_mixed_this_clip = 0;

                // 1. Use up any leftover samples from the previous block
                let buffered_frames = if clip.resampled_buffer.is_empty() { 0 } else { clip.resampled_buffer[0].len() };
                if buffered_frames > 0 {
                    let frames_to_copy = std::cmp::min(frames_to_generate, buffered_frames - clip.output_frames_consumed);
                    for i in 0..frames_to_copy {
                        for ch in 0..output_channels {
                            let source_channel = if clip.resampled_buffer.len() == 1 { 0 } else { ch };
                            let sample = clip.resampled_buffer[source_channel][clip.output_frames_consumed + i];
                            let buffer_idx = (offset_in_block + i) * output_channels + ch;
                            data[buffer_idx] += sample;
                            clip_sum_sq += sample * sample;
                        }
                    }
                    clip_samples_count += frames_to_copy * output_channels;
                    clip.output_frames_consumed += frames_to_copy;
                    frames_mixed_this_clip += frames_to_copy;

                    if clip.output_frames_consumed == buffered_frames {
                        clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                        clip.output_frames_consumed = 0;
                    }
                }

                // 2. If we still need more frames, run the resampler
                if frames_mixed_this_clip < frames_to_generate {
                    let input_slices: Vec<&[f32]> = clip.shared_data.resampler_input.iter()
                        .map(|ch| if clip.input_frames_consumed < ch.len() { &ch[clip.input_frames_consumed..] } else { &[] })
                        .collect();

                    let frames_available = input_slices.get(0).map_or(0, |s| s.len());
                    let frames_needed = clip.resampler.input_frames_next();

                    if frames_available >= frames_needed {
                        let (input_consumed, output_written) = clip.resampler.process_into_buffer(&input_slices, &mut temp_resampler_output, None).unwrap();
                        clip.input_frames_consumed += input_consumed;

                        if output_written > 0 {
                            let frames_to_copy_now = std::cmp::min(frames_to_generate - frames_mixed_this_clip, output_written);
                            
                            for i in 0..frames_to_copy_now {
                                for ch in 0..output_channels {
                                    let source_channel = if temp_resampler_output.len() == 1 { 0 } else { ch };
                                    let sample = temp_resampler_output[source_channel][i];
                                    let buffer_idx = (offset_in_block + frames_mixed_this_clip + i) * output_channels + ch;
                                    data[buffer_idx] += sample;
                                    clip_sum_sq += sample * sample;
                                }
                            }
                            clip_samples_count += frames_to_copy_now * output_channels;

                            if output_written > frames_to_copy_now {
                                let leftover_frames = output_written - frames_to_copy_now;
                                if clip.resampled_buffer.is_empty() {
                                    clip.resampled_buffer = vec![Vec::with_capacity(leftover_frames); output_channels];
                                }
                                for ch in 0..output_channels {
                                    let source_channel = if temp_resampler_output.len() == 1 { 0 } else { ch };
                                    clip.resampled_buffer[ch].extend_from_slice(&temp_resampler_output[source_channel][frames_to_copy_now..output_written]);
                                }
                            }
                        }
                    }
                }

                if clip_samples_count > 0 {
                    let rms = (clip_sum_sq / clip_samples_count as f32).sqrt();
                    clip_volumes.insert(clip.id, rms);
                }
            }

            if track_samples_count > 0 {
                let rms = (track_sum_sq / track_samples_count as f32).sqrt();
                track_volumes.insert(track.id, rms);
            }
        }

        // Calculate master volume
        let mut master_sum_sq = 0.0;
        for sample in data.iter() {
            master_sum_sq += sample * sample;
        }
        let master_rms = (master_sum_sq / data.len() as f32).sqrt();

        self.timeline.playhead += frames_to_process as u64;

        // After processing, send updates
        let _ = self.sender.push(UIEvent::UpdatePlayhead(self.timeline.playhead));
        let _ = self.sender.push(UIEvent::VolumeUpdate {
            master: master_rms,
            clips: clip_volumes,
            tracks: track_volumes,
        });
    }

    fn send_clips_update(&mut self) {
        let tracks_info: Vec<TrackInfo> = self.timeline.tracks.iter().map(|track| {
            let clips_info = track.clips.iter().map(|clip| {
                let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                let ratio = clip.shared_data.source.get_format().sample_rate as f64 / self.timeline.sample_rate as f64;
                let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                ClipInfo {
                    id: clip.id,
                    track_id: clip.track_id,
                    name: clip.shared_data.source.get_name().to_string(),
                    start_time_samples: clip.start_time_samples,
                    length_samples: clip_output_len,
                }
            }).collect();
            TrackInfo {
                id: track.id,
                clips: clips_info,
            }
        }).collect();
        let _ = self.sender.push(UIEvent::TimelineUpdated(tracks_info));
    }
}
