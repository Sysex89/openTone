use std::collections::HashMap;
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{HeapConsumer, HeapProducer};
use rubato::{
    SincFixedIn, SincInterpolationParameters, SincInterpolationType, Resampler
};

use crate::asset_manager::{AssetId, AssetManager, SharedClipData};
use crate::{ClipInfo, ElementInfo, ElementType, LayerInfo};

#[derive(Debug, Clone)]
pub enum UIEvent {
    UpdatePlayhead(u64),
    CueUpdated(Vec<LayerInfo>),
    VolumeUpdate {
        master: f32,
        clips: HashMap<u64, f32>,
        elements: HashMap<u64, f32>,
        layers: HashMap<u64, f32>,
    },
}

/// A sound clip on the cue, holding the sound data and its resampler.
struct SoundClip {
    id: u64,
    element_id: u64,
    asset_id: AssetId,
    shared_data: Arc<SharedClipData>,
    /// Position of clip relative to its containing element (in samples)
    element_offset_samples: u64,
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
    cue: Cue,
}

/// Represents an element containing clips with interactive behaviors.
struct Element {
    id: u64,
    layer_id: u64,
    element_type: ElementType,
    name: String,
    clips: Vec<SoundClip>,
    // Timeline positioning
    start_time_samples: u64,
    duration_samples: u64,
    // State for element playback behavior
    current_index: usize, // For sequential/round-robin
    last_playhead: u64,   // Track last playhead position to detect loops
    loop_count: u32,      // Track number of times element has looped
}

impl Element {
    /// Get the clip that should be playing at the given playhead position
    /// based on the element's type and current state.
    fn get_active_clip_index(&mut self, playhead: u64) -> Option<usize> {
        if self.clips.is_empty() {
            return None;
        }

        // Check if we've looped
        let element_end = self.start_time_samples + self.duration_samples;
        if playhead >= self.start_time_samples && playhead < element_end {
            // We're within the element's bounds
            
            // Check if we've crossed a loop boundary
            if self.duration_samples > 0 {
                let position_in_element = playhead - self.start_time_samples;
                let current_loop = (position_in_element / self.duration_samples) as u32;
                
                if current_loop > self.loop_count {
                    self.loop_count = current_loop;
                    // Advance index for sequential/round-robin on loop
                    match self.element_type {
                        ElementType::Sequential | ElementType::RoundRobin => {
                            self.current_index = (self.current_index + 1) % self.clips.len();
                        }
                        ElementType::Random => {
                            // Use a simple pseudo-random based on loop count
                            // In production, we'd want a proper RNG
                            self.current_index = ((self.loop_count as usize * 7919) + self.id as usize) % self.clips.len();
                        }
                        _ => {}
                    }
                }
            }
            
            self.last_playhead = playhead;
            
            match self.element_type {
                ElementType::Sequential | ElementType::RoundRobin | ElementType::Random => {
                    Some(self.current_index)
                }
                ElementType::Conditional => {
                    // For now, just play the first clip
                    // In the future, this would check game state
                    Some(0)
                }
                ElementType::Crossfade => {
                    // For crossfade, we'd return multiple clips with blend weights
                    // For now, just play all clips (existing behavior)
                    None  // Signal to play all clips
                }
            }
        } else {
            None
        }
    }
}

/// Represents a single layer in the project.
struct Layer {
    id: u64,
    elements: Vec<Element>,
}

/// Represents a cue, containing all audio data and playback state.
struct Cue {
    layers: Vec<Layer>,
    layer_id_counter: u64,
    element_id_counter: u64,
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
            cue: Cue {
                layers: vec![Layer { id: 0, elements: Vec::new() }], // Start with one layer
                layer_id_counter: 1,
                element_id_counter: 0,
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
                EngineMessage::Play => self.cue.is_playing = true,
                EngineMessage::Pause => self.cue.is_playing = false,
                EngineMessage::Stop => {
                    self.cue.is_playing = false;
                    self.cue.playhead = 0;
                    for layer in self.cue.layers.iter_mut() {
                        for element in layer.elements.iter_mut() {
                            // Reset element state
                            element.current_index = 0;
                            element.last_playhead = 0;
                            element.loop_count = 0;
                            
                            for clip in element.clips.iter_mut() {
                                clip.input_frames_consumed = 0;
                                clip.output_frames_consumed = 0;
                                clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                            }
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::AddLayer => {
                    let new_id = self.cue.layer_id_counter;
                    self.cue.layers.push(Layer { id: new_id, elements: Vec::new() });
                    self.cue.layer_id_counter += 1;
                    needs_clip_update = true;
                }
                EngineMessage::AddElement { layer_id, element_type, name, start_time_samples, duration_samples } => {
                    let new_id = self.cue.element_id_counter;
                    self.cue.element_id_counter += 1;
                    
                    if let Some(layer) = self.cue.layers.iter_mut().find(|l| l.id == layer_id) {
                        layer.elements.push(Element {
                            id: new_id,
                            layer_id,
                            element_type,
                            name,
                            clips: Vec::new(),
                            start_time_samples,
                            duration_samples,
                            current_index: 0,
                            last_playhead: 0,
                            loop_count: 0,
                        });
                    }
                    needs_clip_update = true;
                }
                EngineMessage::LoadSound { element_id, asset_id, element_offset_samples } => {
                    match self.asset_manager.get_or_load(&asset_id) {
                        Ok(shared_data) => {
                            let source_rate = shared_data.source.get_format().sample_rate;
                            let target_rate = self.cue.sample_rate;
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

                            let new_id = self.cue.clip_id_counter;
                            self.cue.clip_id_counter += 1;

                            // Find the element and add the clip to it
                            for layer in self.cue.layers.iter_mut() {
                                if let Some(element) = layer.elements.iter_mut().find(|e| e.id == element_id) {
                                    element.clips.push(SoundClip {
                                        id: new_id,
                                        element_id,
                                        asset_id: asset_id.clone(),
                                        shared_data,
                                        element_offset_samples,
                                        resampler,
                                        resampled_buffer: Vec::new(),
                                        input_frames_consumed: 0,
                                        output_frames_consumed: 0,
                                    });
                                    break;
                                }
                            }
                            needs_clip_update = true;
                        }
                        Err(e) => {
                            eprintln!("Error loading sound: {}", e);
                        }
                    }
                }
                EngineMessage::MoveClip { clip_id, new_element_offset_samples, new_element_id } => {
                    let mut clip_to_move = None;
                    // Find and remove the clip from its old element
                    for layer in self.cue.layers.iter_mut() {
                        for element in layer.elements.iter_mut() {
                            if let Some(index) = element.clips.iter().position(|c| c.id == clip_id) {
                                clip_to_move = Some(element.clips.remove(index));
                                break;
                            }
                        }
                        if clip_to_move.is_some() {
                            break;
                        }
                    }

                    // Add the clip to its new element
                    if let Some(mut clip) = clip_to_move {
                        for layer in self.cue.layers.iter_mut() {
                            if let Some(new_element) = layer.elements.iter_mut().find(|e| e.id == new_element_id) {
                                clip.element_offset_samples = new_element_offset_samples;
                                clip.element_id = new_element_id;
                                new_element.clips.push(clip);
                                break;
                            }
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::Seek(position) => {
                    self.cue.playhead = position;
                    for layer in self.cue.layers.iter_mut() {
                        for element in layer.elements.iter_mut() {
                            // Reset element state for new position
                            element.last_playhead = position;
                            if position < element.start_time_samples {
                                element.current_index = 0;
                                element.loop_count = 0;
                            } else if element.duration_samples > 0 {
                                let position_in_element = position - element.start_time_samples;
                                element.loop_count = (position_in_element / element.duration_samples) as u32;
                            }
                            for clip in element.clips.iter_mut() {
                                // Reset transient state for all clips
                                clip.output_frames_consumed = 0;
                                clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());

                                let source_rate = clip.shared_data.source.get_format().sample_rate;
                                let target_rate = self.cue.sample_rate;
                                let ratio = target_rate as f64 / source_rate as f64;
                                
                                let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());

                                // Calculate absolute clip position: element start + clip offset
                                let clip_absolute_start = element.start_time_samples + clip.element_offset_samples;
                                
                                if position < clip_absolute_start {
                                    // Playhead is before this clip starts. Reset its consumption.
                                    clip.input_frames_consumed = 0;
                                } else {
                                    // Playhead is within or after this clip.
                                    let position_within_clip_output = position - clip_absolute_start;
                                    
                                    // Convert the output sample position to an input sample position.
                                    let position_within_clip_input = (position_within_clip_output as f64 / ratio).round() as usize;

                                    // Clamp to the total length of the clip's source audio.
                                    clip.input_frames_consumed = std::cmp::min(position_within_clip_input, clip_input_len);
                                }
                            }
                        }
                    }
                    // Send an update to the UI so the playhead visually updates immediately
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(self.cue.playhead));
                }
                EngineMessage::DeleteClip(clip_id) => {
                    for layer in self.cue.layers.iter_mut() {
                        for element in layer.elements.iter_mut() {
                            element.clips.retain(|c| c.id != clip_id);
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::DeleteElement(element_id) => {
                    for layer in self.cue.layers.iter_mut() {
                        layer.elements.retain(|e| e.id != element_id);
                    }
                    needs_clip_update = true;
                }
                EngineMessage::DuplicateElement(element_id) => {
                    // Find the element to duplicate
                    for layer in self.cue.layers.iter_mut() {
                        if let Some(element) = layer.elements.iter().find(|e| e.id == element_id) {
                            // Create new element with new ID and name
                            let new_element_id = self.cue.element_id_counter;
                            self.cue.element_id_counter += 1;
                            
                            let new_element = Element {
                                id: new_element_id,
                                layer_id: element.layer_id,
                                element_type: element.element_type.clone(),
                                name: format!("{} Copy", element.name),
                                clips: Vec::new(), // Start with empty clips
                                start_time_samples: element.start_time_samples,
                                duration_samples: element.duration_samples,
                                current_index: 0,
                                last_playhead: 0,
                                loop_count: 0,
                            };
                            
                            layer.elements.push(new_element);
                            needs_clip_update = true;
                            break;
                        }
                    }
                }
                EngineMessage::MoveElement { element_id, new_layer_id, new_start_time_samples, new_duration_samples } => {
                    // Find the element and remove it from current layer
                    let mut element_to_move = None;
                    for layer in self.cue.layers.iter_mut() {
                        if let Some(pos) = layer.elements.iter().position(|e| e.id == element_id) {
                            element_to_move = Some(layer.elements.remove(pos));
                            break;
                        }
                    }
                    
                    // Add element to new layer with new positioning
                    if let Some(mut element) = element_to_move {
                        element.layer_id = new_layer_id;
                        element.start_time_samples = new_start_time_samples;
                        element.duration_samples = new_duration_samples;
                        
                        if let Some(target_layer) = self.cue.layers.iter_mut().find(|l| l.id == new_layer_id) {
                            target_layer.elements.push(element);
                        }
                    }
                    needs_clip_update = true;
                }
                EngineMessage::SetElementType { element_id, element_type } => {
                    // Find the element and update its type
                    for layer in self.cue.layers.iter_mut() {
                        if let Some(element) = layer.elements.iter_mut().find(|e| e.id == element_id) {
                            element.element_type = element_type;
                            // Reset playback state when changing type
                            element.current_index = 0;
                            element.loop_count = 0;
                            break;
                        }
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

        if !self.cue.is_playing {
            // If not playing, send zero volume and return.
            let _ = self.sender.push(UIEvent::VolumeUpdate {
                master: 0.0,
                clips: HashMap::new(),
                elements: HashMap::new(),
                layers: HashMap::new(),
            });
            return; // Not playing, so we just output silence.
        }

        let output_channels = 2; // Assuming stereo output for the engine
        let frames_to_process = data.len() / output_channels;
        let block_start_time = self.cue.playhead;
        let block_end_time = block_start_time + frames_to_process as u64;

        let mut clip_volumes = HashMap::new();
        let mut element_volumes = HashMap::new();
        let mut layer_volumes = HashMap::new();

        // Mix audio from all layers, elements, and clips
        for layer in self.cue.layers.iter_mut() {
            let mut layer_sum_sq = 0.0;
            let mut layer_samples_count = 0;

            for element in layer.elements.iter_mut() {
                let mut element_sum_sq = 0.0;
                let mut element_samples_count = 0;

                // Determine which clip(s) should be active based on element type
                let active_clip_index = element.get_active_clip_index(self.cue.playhead);
                
                // Process clips based on element type
                for (clip_index, clip) in element.clips.iter_mut().enumerate() {
                    // Skip clips that aren't active for this element type
                    if let Some(active_idx) = active_clip_index {
                        if clip_index != active_idx {
                            continue;
                        }
                    }
                    // If active_clip_index is None (e.g., Crossfade), play all clips
                let mut clip_sum_sq = 0.0;
                let mut clip_samples_count = 0;

                let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                if clip.input_frames_consumed >= clip_input_len && clip.resampled_buffer.is_empty() {
                    continue; // Clip has been fully consumed.
                }

                // Determine the clip's time range in output samples.
                let ratio = clip.shared_data.source.get_format().sample_rate as f64 / self.cue.sample_rate as f64;
                let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                // Calculate absolute clip position: element start + clip offset within element
                let clip_start_time = element.start_time_samples + clip.element_offset_samples;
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
                        element_sum_sq += clip_sum_sq;
                        element_samples_count += clip_samples_count;
                    }
                }

                if element_samples_count > 0 {
                    let rms = (element_sum_sq / element_samples_count as f32).sqrt();
                    element_volumes.insert(element.id, rms);
                    layer_sum_sq += element_sum_sq;
                    layer_samples_count += element_samples_count;
                }
            }

            if layer_samples_count > 0 {
                let rms = (layer_sum_sq / layer_samples_count as f32).sqrt();
                layer_volumes.insert(layer.id, rms);
            }
        }

        // Calculate master volume
        let mut master_sum_sq = 0.0;
        for sample in data.iter() {
            master_sum_sq += sample * sample;
        }
        let master_rms = (master_sum_sq / data.len() as f32).sqrt();

        self.cue.playhead += frames_to_process as u64;

        // After processing, send updates
        let _ = self.sender.push(UIEvent::UpdatePlayhead(self.cue.playhead));
        let _ = self.sender.push(UIEvent::VolumeUpdate {
            master: master_rms,
            clips: clip_volumes,
            elements: element_volumes,
            layers: layer_volumes,
        });
    }

    fn send_clips_update(&mut self) {
        let layers_info: Vec<LayerInfo> = self.cue.layers.iter().map(|layer| {
            let elements_info = layer.elements.iter().map(|element| {
                let clips_info = element.clips.iter().map(|clip| {
                    let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                    let ratio = clip.shared_data.source.get_format().sample_rate as f64 / self.cue.sample_rate as f64;
                    let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                    ClipInfo {
                        id: clip.id,
                        element_id: clip.element_id,
                        asset_id: clip.asset_id.clone(),
                        name: clip.shared_data.source.get_name().to_string(),
                        element_offset_samples: clip.element_offset_samples,
                        length_samples: clip_output_len,
                    }
                }).collect();
                ElementInfo {
                    id: element.id,
                    layer_id: element.layer_id,
                    element_type: element.element_type.clone(),
                    name: element.name.clone(),
                    clips: clips_info,
                    start_time_samples: element.start_time_samples,
                    duration_samples: element.duration_samples,
                }
            }).collect();
            LayerInfo {
                id: layer.id,
                elements: elements_info,
            }
        }).collect();
        let _ = self.sender.push(UIEvent::CueUpdated(layers_info));
    }
}

#[derive(Debug)]
pub enum EngineMessage {
    Play,
    Pause,
    Stop,
    AddLayer,
    AddElement {
        layer_id: u64,
        element_type: ElementType,
        name: String,
        start_time_samples: u64,
        duration_samples: u64,
    },
    MoveElement {
        element_id: u64,
        new_layer_id: u64,
        new_start_time_samples: u64,
        new_duration_samples: u64,
    },
    SetElementType {
        element_id: u64,
        element_type: ElementType,
    },
    LoadSound {
        element_id: u64,
        asset_id: String,
        element_offset_samples: u64,
    },
    MoveClip {
        clip_id: u64,
        new_element_offset_samples: u64,
        new_element_id: u64,
    },
    Seek(u64),
    DeleteClip(u64),
    DeleteElement(u64),
    DuplicateElement(u64),
}
