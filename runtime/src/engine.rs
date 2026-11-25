use std::collections::HashMap;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use ringbuf::{HeapConsumer, HeapProducer};

use crate::element::element::MIX_CHANNELS;
use crate::element::{Element, ElementType, SoundClip};
use crate::{BankId, CueId, PlaybackState, Session, SessionInfo};

#[derive(Debug, Clone)]
pub enum UIEvent {
    UpdatePlayhead(u64),
    SessionUpdated(SessionInfo),
    BankLoaded(BankId),
    BankUnloaded(BankId),
    /// No audio output could be opened; the engine keeps running silently. Carries the reason.
    OutputUnavailable(String),
    VolumeUpdate {
        master: f32,
        clips: HashMap<u64, f32>,
        elements: HashMap<u64, f32>,
        layers: HashMap<u64, f32>,
    },
}

/// Block size used to pace the engine when no audio device is available.
const NULL_OUTPUT_BLOCK_FRAMES: usize = 512;

/// Build an output stream whose callback renders with the engine received on `handoff`
/// (silence until it arrives).
fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    handoff: std::sync::mpsc::Receiver<AudioEngine>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample + FromSample<f32>,
{
    let mut engine: Option<AudioEngine> = None;
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if engine.is_none() {
                engine = handoff.try_recv().ok();
            }
            match engine.as_mut() {
                Some(e) => e.process_block_typed(data),
                None => data.fill(T::EQUILIBRIUM),
            }
        },
        |err| eprintln!("an error occurred on stream: {}", err),
        None,
    )
}

/// Objects the engine has finished with. They are handed back to the UI side so that
/// freeing them (which can be expensive) never happens on the audio thread.
pub enum Garbage {
    Session(Box<Session>),
}

/// The main audio engine.
/// This will run on a dedicated real-time audio thread.
pub struct AudioEngine {
    receiver: HeapConsumer<EngineMessage>,
    sender: HeapProducer<UIEvent>,
    garbage: HeapProducer<Garbage>,
    session: Session,
    current_cue_id: Option<(BankId, CueId)>,
    is_playing: bool,
    /// Number of interleaved channels in the device buffer.
    output_channels: usize,
    /// Stereo interleaved mix buffer, reused every block.
    mix: Vec<f32>,
}

impl AudioEngine {
    pub fn new(
        receiver: HeapConsumer<EngineMessage>,
        sender: HeapProducer<UIEvent>,
        garbage: HeapProducer<Garbage>,
        sample_rate: u32,
        output_channels: usize,
    ) -> Self {
        let mut engine = Self {
            receiver,
            sender,
            garbage,
            session: Self::default_session("Default Session".to_string(), sample_rate),
            current_cue_id: Some((0, 0)),
            is_playing: false,
            output_channels: output_channels.max(1),
            mix: vec![0.0; 8192 * MIX_CHANNELS],
        };
        // Send initial session update so DAW shows the default bank immediately
        engine.send_session_update();
        engine
    }

    /// A session containing one loaded bank with one empty cue (IDs 0/0).
    fn default_session(name: String, sample_rate: u32) -> Session {
        let mut session = Session::new(name);
        session.global_settings.sample_rate = sample_rate;
        let mut bank = crate::Bank::new(
            0,
            "Default Bank".to_string(),
            crate::LoadPriority::Essential,
        );
        bank.add_cue(crate::Cue::new(0, "Default Cue".to_string(), sample_rate));
        session.add_bank(bank);
        let _ = session.load_bank(0);
        session
    }

    /// Get the current active cue
    fn get_current_cue(&mut self) -> Option<&mut crate::Cue> {
        let (bank_id, cue_id) = self.current_cue_id?;
        self.session.get_bank_mut(bank_id)?.get_cue_mut(cue_id)
    }

    fn get_cue_mut(&mut self, bank_id: BankId, cue_id: CueId) -> Option<&mut crate::Cue> {
        self.session.get_bank_mut(bank_id)?.get_cue_mut(cue_id)
    }

    /// Send session update to UI
    fn send_session_update(&mut self) {
        let mut session_info = SessionInfo::from(&self.session);
        session_info.active_cue = self.current_cue_id;
        let _ = self.sender.push(UIEvent::SessionUpdated(session_info));
    }

    /// Drive the engine from the default output device. If no device is available or the
    /// stream cannot be opened, keep running on a silent real-time clock instead, so the
    /// editor stays fully usable (playback is just inaudible). Never returns.
    pub fn run(self) {
        let engine = match self.start_device_stream() {
            Ok(stream) => {
                // Keep the stream alive for the life of the process. `park` may wake spuriously.
                let _stream = stream;
                loop {
                    std::thread::park();
                }
            }
            Err((mut engine, reason)) => {
                eprintln!("Audio engine: {reason}; continuing without audio output");
                let _ = engine.sender.push(UIEvent::OutputUnavailable(reason));
                *engine
            }
        };
        engine.run_without_device();
    }

    /// Try to open and start the default output stream. On failure the engine is handed back
    /// together with a human-readable reason.
    fn start_device_stream(mut self) -> Result<cpal::Stream, (Box<Self>, String)> {
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            return Err((Box::new(self), "no audio output device found".to_string()));
        };
        let supported = match device.default_output_config() {
            Ok(c) => c,
            Err(e) => {
                return Err((
                    Box::new(self),
                    format!("audio output has no usable configuration: {e}"),
                ));
            }
        };
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        self.output_channels = config.channels.max(1) as usize;

        // cpal takes ownership of the callback when building the stream, so the engine is only
        // sent to it once the stream is running; until then the callback outputs silence.
        let (handoff_tx, handoff_rx) = std::sync::mpsc::sync_channel::<AudioEngine>(1);
        let stream = match sample_format {
            cpal::SampleFormat::F32 => build_stream::<f32>(&device, &config, handoff_rx),
            cpal::SampleFormat::F64 => build_stream::<f64>(&device, &config, handoff_rx),
            cpal::SampleFormat::I16 => build_stream::<i16>(&device, &config, handoff_rx),
            cpal::SampleFormat::I32 => build_stream::<i32>(&device, &config, handoff_rx),
            cpal::SampleFormat::I8 => build_stream::<i8>(&device, &config, handoff_rx),
            cpal::SampleFormat::U16 => build_stream::<u16>(&device, &config, handoff_rx),
            cpal::SampleFormat::U8 => build_stream::<u8>(&device, &config, handoff_rx),
            other => {
                return Err((
                    Box::new(self),
                    format!("unsupported output sample format {other:?}"),
                ));
            }
        };
        let stream = match stream {
            Ok(s) => s,
            Err(e) => return Err((Box::new(self), format!("could not open audio output: {e}"))),
        };
        if let Err(e) = stream.play() {
            return Err((Box::new(self), format!("could not start audio output: {e}")));
        }
        if let Err(std::sync::mpsc::SendError(engine)) = handoff_tx.send(self) {
            return Err((
                Box::new(engine),
                "audio output closed during startup".to_string(),
            ));
        }
        Ok(stream)
    }

    /// Run without an audio device: render blocks at real-time pace and discard them.
    fn run_without_device(mut self) -> ! {
        let channels = self.output_channels;
        let frames = NULL_OUTPUT_BLOCK_FRAMES;
        let rate = self.session.global_settings.sample_rate.max(1);
        let block = std::time::Duration::from_secs_f64(frames as f64 / rate as f64);
        let mut buf = vec![0.0f32; frames * channels];
        let mut next = std::time::Instant::now();
        loop {
            self.process_block(&mut buf);
            next += block;
            let now = std::time::Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now; // fell behind (e.g. machine suspended): don't try to catch up
            }
        }
    }

    /// Render one block of interleaved f32 audio (`output_channels` channels).
    /// This is the heart of the audio engine, called repeatedly by the audio hardware.
    pub fn process_block(&mut self, data: &mut [f32]) {
        self.process_block_typed(data);
    }

    fn process_block_typed<T: Sample + FromSample<f32>>(&mut self, data: &mut [T]) {
        let channels = self.output_channels;
        let frames = data.len() / channels;
        self.render(frames);
        for f in 0..frames {
            let l = self.mix[f * MIX_CHANNELS];
            let r = self.mix[f * MIX_CHANNELS + 1];
            let frame = &mut data[f * channels..(f + 1) * channels];
            if channels == 1 {
                frame[0] = T::from_sample(0.5 * (l + r));
            } else {
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                for s in &mut frame[2..] {
                    *s = T::EQUILIBRIUM;
                }
            }
        }
    }

    fn handle_messages(&mut self) {
        let mut needs_session_update = false;
        while let Some(message) = self.receiver.pop() {
            match message {
                EngineMessage::Play => {
                    self.is_playing = true;
                    if let Some(cue) = self.get_current_cue() {
                        // If user manually dragged (seeked) to a non-zero playhead while stopped,
                        // start from that position instead of resetting to 0.
                        if cue.playback_state == PlaybackState::Stopped && cue.playhead > 0 {
                            // Transition to Playing without resetting playhead / element state (Seek already handled element retime).
                            cue.playback_state = PlaybackState::Playing;
                        } else if cue.playback_state == PlaybackState::Paused {
                            cue.resume();
                        } else {
                            cue.play(); // standard restart
                        }
                    }
                }
                EngineMessage::Pause => {
                    self.is_playing = false;
                    if let Some(cue) = self.get_current_cue() {
                        cue.pause();
                    }
                }
                EngineMessage::Stop => {
                    self.is_playing = false;
                    if let Some(cue) = self.get_current_cue() {
                        cue.stop();
                    }
                    // Immediately notify UI so playhead jumps visually to start.
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(0));
                }
                EngineMessage::AddLayerToCue { bank_id, cue_id } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        let new_layer_id = cue.next_layer_id();
                        let name = format!("Layer {}", cue.layers.len());
                        cue.layers
                            .push(crate::layer::Layer::new(new_layer_id, name));
                    }
                    needs_session_update = true;
                }
                EngineMessage::SetLayerMix {
                    bank_id,
                    cue_id,
                    layer_id,
                    volume,
                    pan,
                    mute,
                    solo,
                } => {
                    if let Some(layer) = self
                        .get_cue_mut(bank_id, cue_id)
                        .and_then(|c| c.get_layer_mut(layer_id))
                    {
                        layer.volume = volume.max(0.0);
                        layer.pan = pan.clamp(-1.0, 1.0);
                        layer.mute = mute;
                        layer.solo = solo;
                    }
                    needs_session_update = true;
                }
                EngineMessage::AddElementToCue {
                    bank_id,
                    cue_id,
                    layer_id,
                    element_type,
                    name,
                    start_time_samples,
                    duration_samples,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        let new_element_id = cue.next_element_id();
                        if let Some(layer) = cue.layers.iter_mut().find(|l| l.id == layer_id) {
                            layer.elements.push(Element::new(
                                new_element_id,
                                layer_id,
                                element_type,
                                name,
                                start_time_samples,
                                duration_samples,
                            ));
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::AddClip {
                    bank_id,
                    cue_id,
                    element_id,
                    mut clip,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        let playhead = cue.playhead;
                        clip.id = cue.next_clip_id();
                        clip.element_id = element_id;
                        if let Some(element) = cue
                            .layers
                            .iter_mut()
                            .flat_map(|l| l.elements.iter_mut())
                            .find(|e| e.id == element_id)
                        {
                            let start = element.start_time_samples + clip.element_offset_samples;
                            clip.retime(playhead, start);
                            element.add_clip(*clip);
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::MoveClip {
                    clip_id,
                    new_element_offset_samples,
                    new_element_id,
                } => {
                    if let Some(cue) = self.get_current_cue() {
                        let playhead = cue.playhead;
                        let clip_to_move = cue
                            .layers
                            .iter_mut()
                            .flat_map(|l| l.elements.iter_mut())
                            .find_map(|e| {
                                e.clips
                                    .iter()
                                    .position(|c| c.id == clip_id)
                                    .map(|i| e.clips.remove(i))
                            });
                        if let Some(mut clip) = clip_to_move {
                            let old_element_id = clip.element_id;
                            let target_id = if cue
                                .layers
                                .iter()
                                .any(|l| l.elements.iter().any(|e| e.id == new_element_id))
                            {
                                clip.element_offset_samples = new_element_offset_samples;
                                new_element_id
                            } else {
                                old_element_id // target vanished: put the clip back where it was
                            };
                            if let Some(el) = cue
                                .layers
                                .iter_mut()
                                .flat_map(|l| l.elements.iter_mut())
                                .find(|e| e.id == target_id)
                            {
                                clip.element_id = target_id;
                                clip.retime(
                                    playhead,
                                    el.start_time_samples + clip.element_offset_samples,
                                );
                                el.clips.push(clip);
                            }
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::Seek(position) => {
                    let new_playhead = self.get_current_cue().map(|cue| {
                        cue.seek(position);
                        let sr = cue.sample_rate;
                        for layer in cue.layers.iter_mut() {
                            for element in layer.elements.iter_mut() {
                                element.retime_clips_for_playhead(position, sr);
                            }
                        }
                        cue.playhead
                    });
                    if let Some(ph) = new_playhead {
                        let _ = self.sender.push(UIEvent::UpdatePlayhead(ph));
                    }
                }
                EngineMessage::DeleteClip(clip_id) => {
                    if let Some(cue) = self.get_current_cue() {
                        for layer in cue.layers.iter_mut() {
                            for element in layer.elements.iter_mut() {
                                element.remove_clip(clip_id);
                            }
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::DeleteElementInCue {
                    bank_id,
                    cue_id,
                    element_id,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        for layer in cue.layers.iter_mut() {
                            layer.elements.retain(|e| e.id != element_id);
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::DuplicateElementInCue {
                    bank_id,
                    cue_id,
                    element_id,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        let new_element_id = cue.next_element_id();
                        for layer in cue.layers.iter_mut() {
                            if let Some(element) =
                                layer.elements.iter().find(|e| e.id == element_id)
                            {
                                // Clips are not copied (they own resampler state); see project docs.
                                let copy = element.duplicate_without_clips(
                                    new_element_id,
                                    format!("{} Copy", element.name),
                                );
                                layer.elements.push(copy);
                                break;
                            }
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::MoveElementInCue {
                    bank_id,
                    cue_id,
                    element_id,
                    new_layer_id,
                    new_start_time_samples,
                    new_duration_samples,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id) {
                        let playhead = cue.playhead;
                        let sr = cue.sample_rate;
                        let mut found = None;
                        for layer in cue.layers.iter_mut() {
                            if let Some(pos) =
                                layer.elements.iter().position(|e| e.id == element_id)
                            {
                                found = Some((layer.id, layer.elements.remove(pos)));
                                break;
                            }
                        }
                        if let Some((old_layer_id, mut element)) = found {
                            let target_layer_id = if cue.layers.iter().any(|l| l.id == new_layer_id)
                            {
                                new_layer_id
                            } else {
                                old_layer_id
                            };
                            element.layer_id = target_layer_id;
                            element.start_time_samples = new_start_time_samples;
                            element.duration_samples = new_duration_samples;
                            element.retime_clips_for_playhead(playhead, sr);
                            if let Some(target) =
                                cue.layers.iter_mut().find(|l| l.id == target_layer_id)
                            {
                                target.elements.push(element);
                            }
                        }
                    }
                    needs_session_update = true;
                }
                EngineMessage::SetElementTypeInCue {
                    bank_id,
                    cue_id,
                    element_id,
                    element_type,
                } => {
                    if let Some(cue) = self.get_cue_mut(bank_id, cue_id)
                        && let Some(element) = cue
                            .layers
                            .iter_mut()
                            .flat_map(|l| l.elements.iter_mut())
                            .find(|e| e.id == element_id)
                    {
                        element.element_type = element_type;
                    }
                    needs_session_update = true;
                }
                EngineMessage::CreateBank {
                    name,
                    load_priority,
                } => {
                    let bank_id = self.session.allocate_bank_id();
                    self.session
                        .add_bank(crate::Bank::new(bank_id, name, load_priority));
                    needs_session_update = true;
                }
                EngineMessage::LoadBank(bank_id) => {
                    if self.session.load_bank(bank_id).is_ok() {
                        let _ = self.sender.push(UIEvent::BankLoaded(bank_id));
                        needs_session_update = true;
                    }
                }
                EngineMessage::UnloadBank(bank_id) => {
                    if self.session.unload_bank(bank_id).is_ok() {
                        let _ = self.sender.push(UIEvent::BankUnloaded(bank_id));
                        needs_session_update = true;
                    }
                }
                EngineMessage::DeleteBank(bank_id) => {
                    if self.session.remove_bank(bank_id).is_ok() {
                        if matches!(self.current_cue_id, Some((b, _)) if b == bank_id) {
                            self.current_cue_id = None;
                            self.is_playing = false;
                        }
                        needs_session_update = true;
                    }
                }
                EngineMessage::RenameBank { bank_id, new_name } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        bank.name = new_name;
                    }
                    needs_session_update = true;
                }
                EngineMessage::CreateCue { bank_id, name } => {
                    let sample_rate = self.session.global_settings.sample_rate;
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        let cue_id = bank.allocate_cue_id();
                        bank.add_cue(crate::Cue::new(cue_id, name, sample_rate));
                    }
                    needs_session_update = true;
                }
                EngineMessage::SelectCue { bank_id, cue_id } => {
                    if self.current_cue_id != Some((bank_id, cue_id)) {
                        // Leave the previous cue stopped so it restarts cleanly when reselected.
                        if let Some(cue) = self.get_current_cue() {
                            cue.stop();
                        }
                        self.is_playing = false;
                        self.current_cue_id = Some((bank_id, cue_id));
                        let _ = self.sender.push(UIEvent::UpdatePlayhead(0));
                    }
                    needs_session_update = true;
                }
                EngineMessage::DeleteCue { bank_id, cue_id } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        bank.remove_cue(cue_id);
                    }
                    if self.current_cue_id == Some((bank_id, cue_id)) {
                        self.current_cue_id = None;
                        self.is_playing = false;
                    }
                    needs_session_update = true;
                }
                EngineMessage::SetLoopEnabled { enabled } => {
                    if let Some(cue) = self.get_current_cue() {
                        cue.loop_enabled = enabled;
                    }
                }
                EngineMessage::SetLoopRange { start, end } => {
                    if let Some(cue) = self.get_current_cue() {
                        let min_len = (cue.sample_rate as f32 * 0.01) as u64; // 10ms minimum
                        let s = start;
                        let mut e = end.max(s + 1);
                        if e - s < min_len {
                            e = s + min_len;
                        }
                        cue.loop_start = s;
                        cue.loop_end = e;
                    }
                }
                EngineMessage::SaveProject { path } => {
                    self.session.project_path = Some(path);
                    needs_session_update = true;
                }
                EngineMessage::ReplaceSession {
                    session,
                    active_cue,
                } => {
                    let old = std::mem::replace(&mut self.session, *session);
                    self.retire(old);
                    self.current_cue_id = active_cue;
                    self.is_playing = false;
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(0));
                    needs_session_update = true;
                }
                EngineMessage::NewProject { name, sample_rate } => {
                    let sr = sample_rate.unwrap_or(self.session.global_settings.sample_rate);
                    let old = std::mem::replace(&mut self.session, Self::default_session(name, sr));
                    self.retire(old);
                    self.current_cue_id = Some((0, 0));
                    self.is_playing = false;
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(0));
                    needs_session_update = true;
                }
            }
        }
        if needs_session_update {
            self.send_session_update();
        }
    }

    /// Hand a session back to the UI side to be freed off the audio thread.
    fn retire(&mut self, session: Session) {
        // If the garbage queue is full we have no choice but to drop it here.
        let _ = self.garbage.push(Garbage::Session(Box::new(session)));
    }

    /// Render `frames` frames of stereo audio into `self.mix`.
    fn render(&mut self, frames: usize) {
        self.handle_messages();

        if self.mix.len() < frames * MIX_CHANNELS {
            // Only happens if the device hands us an unusually large block.
            self.mix.resize(frames * MIX_CHANNELS, 0.0);
        }
        let mix_len = frames * MIX_CHANNELS;
        self.mix[..mix_len].fill(0.0);

        if !self.is_playing {
            let _ = self.sender.push(UIEvent::VolumeUpdate {
                master: 0.0,
                clips: HashMap::new(),
                elements: HashMap::new(),
                layers: HashMap::new(),
            });
            return;
        }

        let mut clip_volumes = HashMap::new();
        let mut element_volumes = HashMap::new();
        let mut layer_volumes = HashMap::new();

        let Some((bank_id, cue_id)) = self.current_cue_id else {
            return;
        };
        let Some(cue) = self
            .session
            .get_bank_mut(bank_id)
            .and_then(|b| b.get_cue_mut(cue_id))
        else {
            return;
        };
        let mix = &mut self.mix[..mix_len];

        let block_start = cue.playhead;
        let block_end = block_start + frames as u64;
        let any_solo = cue.layers.iter().any(|l| l.solo);

        for layer in cue.layers.iter_mut() {
            let layer_gains = if layer.is_audible(any_solo) {
                let (l, r) = layer.apply_pan(1.0, 1.0);
                [l, r]
            } else {
                [0.0, 0.0]
            };
            let mut layer_sum_sq = 0.0;
            let mut layer_samples = 0usize;
            for element in layer.elements.iter_mut() {
                // Evaluate at the element start if it begins inside this block, so the
                // first partial block of the element is not skipped.
                let eval_at = if element.start_time_samples >= block_end {
                    block_start
                } else {
                    block_start.max(element.start_time_samples)
                };
                let active = element.prepare_mix_set(eval_at) as usize;
                let element_end = element.start_time_samples + element.duration_samples;
                let mut element_sum_sq = 0.0;
                let mut element_samples = 0usize;
                for mi in 0..active {
                    let (clip_index, weight) = element.active_mix[mi];
                    let element_start = element.start_time_samples;
                    let Some(clip) = element.clips.get_mut(clip_index as usize) else {
                        continue;
                    };
                    if clip.is_finished() {
                        continue;
                    }
                    let clip_start = element_start + clip.element_offset_samples;
                    let clip_end = (clip_start + clip.output_len()).min(element_end);
                    if clip_start >= block_end || clip_end <= block_start {
                        continue;
                    }
                    let from = clip_start.max(block_start);
                    let to = clip_end.min(block_end);
                    let offset = (from - block_start) as usize;
                    let n = (to - from) as usize;
                    let gains = [layer_gains[0] * weight, layer_gains[1] * weight];
                    let sum_sq = clip.render_into(&mut mix[offset * MIX_CHANNELS..], n, gains);
                    let count = n * MIX_CHANNELS;
                    if count > 0 {
                        clip_volumes.insert(clip.id, (sum_sq / count as f32).sqrt());
                        element_sum_sq += sum_sq;
                        element_samples += count;
                    }
                }
                if element_samples > 0 {
                    element_volumes
                        .insert(element.id, (element_sum_sq / element_samples as f32).sqrt());
                    layer_sum_sq += element_sum_sq;
                    layer_samples += element_samples;
                }
            }
            if layer_samples > 0 {
                layer_volumes.insert(layer.id, (layer_sum_sq / layer_samples as f32).sqrt());
            }
        }

        let master_sum_sq: f32 = mix.iter().map(|s| s * s).sum();
        let master_rms = if mix_len > 0 {
            (master_sum_sq / mix_len as f32).sqrt()
        } else {
            0.0
        };

        cue.playhead += frames as u64;
        if cue.loop_enabled && cue.loop_end > cue.loop_start && cue.playhead >= cue.loop_end {
            let span = cue.loop_end - cue.loop_start;
            let overshoot = cue.playhead - cue.loop_end;
            cue.playhead = cue.loop_start + overshoot.min(span - 1);
            let wrapped = cue.playhead;
            let sr = cue.sample_rate;
            for layer in cue.layers.iter_mut() {
                for element in layer.elements.iter_mut() {
                    element.reset_to_position(wrapped);
                    element.begin_new_pass();
                    element.retime_clips_for_playhead(wrapped, sr);
                }
            }
        }
        let playhead = cue.playhead;
        let _ = self.sender.push(UIEvent::UpdatePlayhead(playhead));
        let _ = self.sender.push(UIEvent::VolumeUpdate {
            master: master_rms,
            clips: clip_volumes,
            elements: element_volumes,
            layers: layer_volumes,
        });
    }
}

pub enum EngineMessage {
    Play,
    Pause,
    Stop,
    AddLayerToCue {
        bank_id: BankId,
        cue_id: CueId,
    },
    SetLayerMix {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        volume: f32,
        pan: f32,
        mute: bool,
        solo: bool,
    },
    AddElementToCue {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        element_type: ElementType,
        name: String,
        start_time_samples: u64,
        duration_samples: u64,
    },
    MoveElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        new_layer_id: u64,
        new_start_time_samples: u64,
        new_duration_samples: u64,
    },
    SetElementTypeInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        element_type: ElementType,
    },
    /// Add a prebuilt clip (see `AudioEngineHandle::load_clip`). The engine assigns its ID.
    AddClip {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        clip: Box<SoundClip>,
    },
    MoveClip {
        clip_id: u64,
        new_element_offset_samples: u64,
        new_element_id: u64,
    },
    Seek(u64),
    DeleteClip(u64),
    DeleteElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    },
    DuplicateElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    },
    CreateBank {
        name: String,
        load_priority: crate::LoadPriority,
    },
    LoadBank(BankId),
    UnloadBank(BankId),
    DeleteBank(BankId),
    RenameBank {
        bank_id: BankId,
        new_name: String,
    },
    CreateCue {
        bank_id: BankId,
        name: String,
    },
    SelectCue {
        bank_id: BankId,
        cue_id: CueId,
    },
    DeleteCue {
        bank_id: BankId,
        cue_id: CueId,
    },
    SetLoopEnabled {
        enabled: bool,
    },
    SetLoopRange {
        start: u64,
        end: u64,
    },
    /// Record where the project was saved.
    SaveProject {
        path: std::path::PathBuf,
    },
    /// Swap in a fully built session (e.g. a loaded project). Built off the audio thread.
    ReplaceSession {
        session: Box<Session>,
        active_cue: Option<(BankId, CueId)>,
    },
    NewProject {
        name: String,
        sample_rate: Option<u32>,
    },
}

impl std::fmt::Debug for EngineMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineMessage::AddClip {
                bank_id,
                cue_id,
                element_id,
                clip,
            } => f
                .debug_struct("AddClip")
                .field("bank_id", bank_id)
                .field("cue_id", cue_id)
                .field("element_id", element_id)
                .field("asset_id", &clip.asset_id)
                .finish(),
            EngineMessage::ReplaceSession {
                session,
                active_cue,
            } => f
                .debug_struct("ReplaceSession")
                .field("session", &session.name)
                .field("active_cue", active_cue)
                .finish(),
            EngineMessage::Play => f.write_str("Play"),
            EngineMessage::Pause => f.write_str("Pause"),
            EngineMessage::Stop => f.write_str("Stop"),
            _ => f.write_str("EngineMessage"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_manager::SharedClipData;
    use crate::sound::{SoundFormat, SoundSource};
    use ringbuf::HeapRb;
    use std::sync::Arc;

    const SR: u32 = 48_000;
    const BLOCK: usize = 512;

    struct Rig {
        engine: AudioEngine,
        tx: HeapProducer<EngineMessage>,
        rx: HeapConsumer<UIEvent>,
        _garbage: HeapConsumer<Garbage>,
    }

    impl Rig {
        fn new() -> Self {
            let (tx, erx) = HeapRb::<EngineMessage>::new(1024).split();
            let (etx, rx) = HeapRb::<UIEvent>::new(1 << 16).split();
            let (gtx, grx) = HeapRb::<Garbage>::new(16).split();
            Self {
                engine: AudioEngine::new(erx, etx, gtx, SR, 2),
                tx,
                rx,
                _garbage: grx,
            }
        }
        fn send(&mut self, m: EngineMessage) {
            assert!(self.tx.push(m).is_ok());
        }
        /// Render one block; returns interleaved stereo output.
        fn block(&mut self) -> Vec<f32> {
            let mut buf = vec![0.0f32; BLOCK * 2];
            self.engine.process_block(&mut buf);
            buf
        }
        fn last_session(&mut self) -> Option<SessionInfo> {
            let mut last = None;
            while let Some(ev) = self.rx.pop() {
                if let UIEvent::SessionUpdated(s) = ev {
                    last = Some(s);
                }
            }
            last
        }
        fn cue(&mut self) -> &mut crate::Cue {
            self.engine.get_current_cue().unwrap()
        }
        /// Layer 0 with one element spanning `[start, start+dur)`.
        fn with_element(mut self, element_type: ElementType, start: u64, dur: u64) -> Self {
            self.send(EngineMessage::AddLayerToCue {
                bank_id: 0,
                cue_id: 0,
            });
            self.send(EngineMessage::AddElementToCue {
                bank_id: 0,
                cue_id: 0,
                layer_id: 0,
                element_type,
                name: "e".into(),
                start_time_samples: start,
                duration_samples: dur,
            });
            self.block();
            self
        }
        fn add_clip(&mut self, element_id: u64, channels: usize, frames: usize, value: f32) {
            self.send(EngineMessage::AddClip {
                bank_id: 0,
                cue_id: 0,
                element_id,
                clip: Box::new(dc_clip(channels, frames, value)),
            });
        }
    }

    /// A clip holding a constant (DC) signal, resampled 1:1.
    fn dc_clip(channels: usize, frames: usize, value: f32) -> SoundClip {
        let format = SoundFormat {
            sample_rate: SR,
            channels: channels as u16,
            bits_per_sample: 32,
        };
        let source = SoundSource::new(
            "dc.wav".into(),
            format,
            true,
            "dc.wav".into(),
            frames as u64,
            vec![],
        );
        let shared = Arc::new(SharedClipData {
            source,
            resampler_input: vec![vec![value; frames]; channels],
        });
        SoundClip::new(0, 0, "dc.wav".into(), shared, 0, SR).unwrap()
    }

    fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0, |a, b| a.max(b.abs()))
    }

    #[test]
    fn mono_clip_plays_on_both_channels() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, 1, SR as usize, 0.5);
        rig.send(EngineMessage::Play);
        let mut out = Vec::new();
        for _ in 0..8 {
            out.extend(rig.block());
        }
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
        assert!(
            peak(&left) > 0.4 && peak(&right) > 0.4,
            "mono source should reach both channels"
        );
    }

    #[test]
    fn add_clip_publishes_session_update() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.last_session();
        rig.add_clip(0, 2, 1000, 0.5);
        rig.block();
        let session = rig.last_session().expect("SessionUpdated after AddClip");
        let clip = &session.banks[0].cue_infos[0].layers[0].elements[0].clips[0];
        assert_eq!(clip.length_samples, 1000);
        assert_eq!(session.active_cue, Some((0, 0)));
    }

    #[test]
    fn round_robin_advances_each_cue_loop() {
        let mut rig = Rig::new().with_element(ElementType::RoundRobin, 0, SR as u64);
        rig.add_clip(0, 2, SR as usize, 0.25);
        rig.add_clip(0, 2, SR as usize, 0.5);
        rig.send(EngineMessage::SetLoopEnabled { enabled: true });
        rig.send(EngineMessage::SetLoopRange {
            start: 0,
            end: SR as u64,
        });
        rig.send(EngineMessage::Play);
        let mut passes = Vec::new();
        for _ in 0..(SR as usize * 4 / BLOCK) {
            rig.block();
            let el = &rig.cue().layers[0].elements[0];
            if passes.last() != Some(&(el.loop_count, el.current_index)) {
                passes.push((el.loop_count, el.current_index));
            }
        }
        let indices: Vec<usize> = passes.iter().map(|p| p.1).collect();
        assert!(
            indices.len() >= 4,
            "expected several passes, got {passes:?}"
        );
        assert_eq!(&indices[..4], &[0, 1, 0, 1]);
    }

    #[test]
    fn sequential_restarts_after_stop() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, 1024);
        rig.add_clip(0, 2, 1024, 0.25);
        rig.add_clip(0, 2, 1024, 0.5);
        rig.send(EngineMessage::SetLoopEnabled { enabled: true });
        rig.send(EngineMessage::SetLoopRange {
            start: 0,
            end: 1024,
        });
        rig.send(EngineMessage::Play);
        for _ in 0..6 {
            rig.block();
        }
        assert_eq!(rig.cue().layers[0].elements[0].current_index, 1);
        rig.send(EngineMessage::Stop);
        rig.send(EngineMessage::Play);
        rig.block();
        assert_eq!(rig.cue().layers[0].elements[0].current_index, 0);
    }

    #[test]
    fn layer_mute_solo_and_volume() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, 2, SR as usize, 0.5);
        rig.send(EngineMessage::Play);
        for _ in 0..2 {
            rig.block();
        }
        let loud = peak(&rig.block());
        assert!(loud > 0.4);

        rig.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            volume: 0.5,
            pan: 0.0,
            mute: false,
            solo: false,
        });
        let half = peak(&rig.block());
        assert!(
            (half - loud * 0.5).abs() < 0.02,
            "volume 0.5 should halve output ({loud} -> {half})"
        );

        rig.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            volume: 1.0,
            pan: 0.0,
            mute: true,
            solo: false,
        });
        assert_eq!(peak(&rig.block()), 0.0, "muted layer must be silent");

        // Soloing another layer silences this one.
        rig.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            volume: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
        });
        rig.send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
        rig.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id: 1,
            volume: 1.0,
            pan: 0.0,
            mute: false,
            solo: true,
        });
        assert_eq!(
            peak(&rig.block()),
            0.0,
            "non-soloed layer must be silent while another layer is soloed"
        );
    }

    #[test]
    fn hard_pan_left_silences_right() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, 2, SR as usize, 0.5);
        rig.send(EngineMessage::SetLayerMix {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            volume: 1.0,
            pan: -1.0,
            mute: false,
            solo: false,
        });
        rig.send(EngineMessage::Play);
        for _ in 0..2 {
            rig.block();
        }
        let out = rig.block();
        let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
        assert!(peak(&out) > 0.4);
        assert_eq!(peak(&right), 0.0);
    }

    #[test]
    fn clip_tail_shorter_than_resampler_chunk_is_played() {
        // 1500 frames is not a multiple of the 1024-frame resampler chunk.
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, 2, 1500, 0.5);
        rig.send(EngineMessage::Play);
        let mut out = Vec::new();
        for _ in 0..6 {
            out.extend(rig.block());
        }
        let frame_1400 = out[1400 * 2];
        assert!(
            frame_1400.abs() > 0.3,
            "tail of the clip should be audible, got {frame_1400}"
        );
    }

    #[test]
    fn clip_timing_matches_the_timeline() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 0, SR as u64);
        rig.add_clip(0, 2, 1500, 0.5);
        rig.send(EngineMessage::Play);
        let mut out = Vec::new();
        for _ in 0..4 {
            out.extend(rig.block());
        }
        assert!(
            out[10 * 2] > 0.4,
            "audio starts at the clip start, got {}",
            out[20]
        );
        assert!(
            out[1490 * 2] > 0.3,
            "the last frames are not cut off, got {}",
            out[1490 * 2]
        );
        assert!(out[1600 * 2].abs() < 0.01, "silence after the clip ends");
    }

    #[test]
    fn element_starting_mid_block_is_not_skipped() {
        let mut rig = Rig::new().with_element(ElementType::Sequential, 100, SR as u64);
        rig.add_clip(0, 2, SR as usize, 0.5);
        rig.send(EngineMessage::Play);
        let first = rig.block();
        assert_eq!(peak(&first[..200]), 0.0, "nothing before the element start");
        assert!(
            peak(&first) > 0.3,
            "element starting inside the first block should sound in that block"
        );
    }

    #[test]
    fn bank_and_cue_ids_are_not_reused() {
        let mut rig = Rig::new();
        rig.send(EngineMessage::CreateBank {
            name: "A".into(),
            load_priority: crate::LoadPriority::OnDemand,
        }); // id 1
        rig.send(EngineMessage::CreateBank {
            name: "B".into(),
            load_priority: crate::LoadPriority::OnDemand,
        }); // id 2
        rig.send(EngineMessage::DeleteBank(1));
        rig.send(EngineMessage::CreateBank {
            name: "C".into(),
            load_priority: crate::LoadPriority::OnDemand,
        }); // must be id 3
        rig.send(EngineMessage::CreateCue {
            bank_id: 0,
            name: "c1".into(),
        }); // id 1
        rig.send(EngineMessage::DeleteCue {
            bank_id: 0,
            cue_id: 1,
        });
        rig.send(EngineMessage::CreateCue {
            bank_id: 0,
            name: "c2".into(),
        }); // must be id 2
        rig.block();
        let s = rig.last_session().unwrap();
        let banks: Vec<(u64, &str)> = s.banks.iter().map(|b| (b.id, b.name.as_str())).collect();
        assert_eq!(banks, vec![(0, "Default Bank"), (2, "B"), (3, "C")]);
        let cues: Vec<(u64, &str)> = s.banks[0]
            .cue_infos
            .iter()
            .map(|c| (c.id, c.name.as_str()))
            .collect();
        assert_eq!(cues, vec![(0, "Default Cue"), (2, "c2")]);
    }

    #[test]
    fn deleting_active_cue_clears_selection_and_stops() {
        let mut rig = Rig::new();
        rig.send(EngineMessage::Play);
        rig.send(EngineMessage::DeleteCue {
            bank_id: 0,
            cue_id: 0,
        });
        rig.block();
        assert_eq!(rig.last_session().unwrap().active_cue, None);
        assert!(!rig.engine.is_playing);
    }

    #[test]
    fn replace_session_retires_old_session() {
        let mut rig = Rig::new();
        let mut session = Session::new("Loaded".into());
        let mut bank = crate::Bank::new(5, "Loaded Bank".into(), crate::LoadPriority::Essential);
        bank.add_cue(crate::Cue::new(7, "Loaded Cue".into(), SR));
        session.add_bank(bank);
        rig.send(EngineMessage::ReplaceSession {
            session: Box::new(session),
            active_cue: Some((5, 7)),
        });
        rig.block();
        let s = rig.last_session().unwrap();
        assert_eq!(s.name, "Loaded");
        assert_eq!(s.active_cue, Some((5, 7)));
        assert!(
            matches!(rig._garbage.pop(), Some(Garbage::Session(old)) if old.name == "Default Session")
        );
    }

    #[test]
    fn non_stereo_devices_are_supported() {
        let (_tx, erx) = HeapRb::<EngineMessage>::new(16).split();
        let (etx, _rx) = HeapRb::<UIEvent>::new(1 << 12).split();
        let (gtx, _grx) = HeapRb::<Garbage>::new(4).split();
        for channels in [1usize, 6] {
            let (_tx, erx) = HeapRb::<EngineMessage>::new(16).split();
            let (etx, _rx) = HeapRb::<UIEvent>::new(1 << 12).split();
            let (gtx, _grx) = HeapRb::<Garbage>::new(4).split();
            let mut engine = AudioEngine::new(erx, etx, gtx, SR, channels);
            let mut buf = vec![1.0f32; 256 * channels];
            engine.process_block(&mut buf);
            assert!(buf.iter().all(|s| *s == 0.0));
        }
        let mut engine = AudioEngine::new(erx, etx, gtx, SR, 2);
        let mut buf = vec![1i16; 512];
        engine.process_block_typed(&mut buf);
        assert!(buf.iter().all(|s| *s == 0));
    }
}
