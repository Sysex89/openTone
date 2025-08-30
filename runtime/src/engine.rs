use crate::sound::Sound;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{HeapConsumer, HeapProducer};
use rubato::{Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType};

/// Messages sent from the UI thread to the audio engine.
#[derive(Debug)]
pub enum EngineMessage {
    Play,
    Pause,
    Stop,
    LoadSound(Sound),
}

/// Events sent from the audio engine back to the UI thread.
#[derive(Debug)]
pub enum UIEvent {
    UpdatePlayhead(u64),
}

/// A sound clip on the timeline, holding the sound data and its resampler.
struct SoundClip {
    _sound: Sound,
    start_time_samples: u64,
    ratio: f64,
    // Each clip has its own resampler to convert its audio to the engine's sample rate.
    resampler: SincFixedIn<f32>,
    // The de-interleaved audio data required by the resampler.
    resampler_input: Vec<Vec<f32>>,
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
    timeline: Timeline,
}

/// Represents the project's timeline, containing all audio data and playback state.
struct Timeline {
    clips: Vec<SoundClip>,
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
            timeline: Timeline {
                clips: Vec::new(),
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
        while let Some(message) = self.receiver.pop() {
            match message {
                EngineMessage::Play => self.timeline.is_playing = true,
                EngineMessage::Pause => self.timeline.is_playing = false,
                EngineMessage::Stop => {
                    self.timeline.is_playing = false;
                    self.timeline.playhead = 0;
                    // Also reset the resamplers for all clips
                    for clip in self.timeline.clips.iter_mut() {
                        clip.input_frames_consumed = 0;
                        clip.output_frames_consumed = 0;
                        clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                    }
                }
                EngineMessage::LoadSound(mut sound) => {
                    if !sound.is_loaded() {
                        sound.load().unwrap();
                    }
                    println!("Audio engine received sound: {}", sound.get_name());

                    let source_rate = sound.get_format().sample_rate;
                    let target_rate = self.timeline.sample_rate;
                    let source_channels = sound.get_format().channels as usize;
                    let ratio = target_rate as f64 / source_rate as f64;

                    // Create the resampler
                    let resampler = SincFixedIn::<f32>::new(
                        ratio,
                        2.0, // Sinc len, not critical for now
                        SincInterpolationParameters {
                            sinc_len: 256,
                            f_cutoff: 0.95,
                            interpolation: SincInterpolationType::Linear,
                            oversampling_factor: 256,
                            window: rubato::WindowFunction::BlackmanHarris2,
                        },
                        1024, // Chunk size, can be tuned
                        source_channels,
                    )
                    .unwrap();

                    // De-interleave the source samples for the resampler
                    let samples_i16 = sound.get_samples().unwrap();
                    let samples_f32: Vec<f32> =
                        samples_i16.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                    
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

                    // Place the new clip at the current playhead position.
                    let start_time_samples = self.timeline.playhead;

                    self.timeline.clips.push(SoundClip {
                        _sound: sound,
                        start_time_samples,
                        ratio,
                        resampler,
                        resampler_input,
                        resampled_buffer: Vec::new(), // Initially empty
                        input_frames_consumed: 0,
                        output_frames_consumed: 0,
                    });
                }
            }
        }

        // Zero out the buffer to start with silence.
        for sample in data.iter_mut() {
            *sample = 0.0;
        }

        if !self.timeline.is_playing {
            return; // Not playing, so we just output silence.
        }

        let output_channels = 2; // Assuming stereo output for the engine
        let frames_to_process = data.len() / output_channels;
        let block_start_time = self.timeline.playhead;
        let block_end_time = block_start_time + frames_to_process as u64;

        // Mix audio from all clips
        for clip in self.timeline.clips.iter_mut() {
            let clip_input_len = clip.resampler_input.get(0).map_or(0, |ch| ch.len());
            if clip.input_frames_consumed >= clip_input_len && clip.resampled_buffer.is_empty() {
                continue; // Clip has been fully consumed.
            }

            // Determine the clip's time range in output samples.
            // This is an estimation, but it's good enough for checking block overlaps.
            let clip_output_len = (clip_input_len as f64 * clip.ratio).ceil() as u64;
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
                        let buffer_idx = (offset_in_block + i) * output_channels + ch;
                        data[buffer_idx] += clip.resampled_buffer[source_channel][clip.output_frames_consumed + i];
                    }
                }
                clip.output_frames_consumed += frames_to_copy;
                frames_mixed_this_clip += frames_to_copy;

                if clip.output_frames_consumed == buffered_frames {
                    clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                    clip.output_frames_consumed = 0;
                }
            }

            // 2. If we still need more frames, run the resampler
            if frames_mixed_this_clip < frames_to_generate {
                let input_slices: Vec<&[f32]> = clip.resampler_input.iter()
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
                                let buffer_idx = (offset_in_block + frames_mixed_this_clip + i) * output_channels + ch;
                                data[buffer_idx] += temp_resampler_output[source_channel][i];
                            }
                        }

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
        }

        self.timeline.playhead += frames_to_process as u64;

        // After processing, send the new playhead position back to the UI.
        // Use `try_send` to avoid blocking the audio thread if the buffer is full.
        let _ = self.sender.push(UIEvent::UpdatePlayhead(self.timeline.playhead));
    }
}
