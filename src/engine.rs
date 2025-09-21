use std::collections::HashMap;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{HeapConsumer, HeapProducer};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType
};

use crate::asset_manager::AssetManager;
use crate::{Session, SessionInfo, BankId, CueId, PlaybackState};
use std::fs;
use crate::layer::LayerInfo;
use crate::element::{ElementType, ElementInfo, ClipInfo, SoundClip};

#[derive(Debug, Clone)]
pub enum UIEvent {
    UpdatePlayhead(u64),
    SessionUpdated(SessionInfo),
    CueUpdated(Vec<LayerInfo>),
    BankLoaded(BankId),
    BankUnloaded(BankId),
    VolumeUpdate {
        master: f32,
        clips: HashMap<u64, f32>,
        elements: HashMap<u64, f32>,
        layers: HashMap<u64, f32>,
    },
}


/// The main audio engine.
/// This will run on a dedicated real-time audio thread.
pub struct AudioEngine {
    receiver: HeapConsumer<EngineMessage>,
    sender: HeapProducer<UIEvent>,
    asset_manager: AssetManager,
    session: Session,
    current_cue_id: Option<(BankId, CueId)>,
    is_playing: bool,
}



impl AudioEngine {
    pub fn new(
        receiver: HeapConsumer<EngineMessage>,
        sender: HeapProducer<UIEvent>,
        sample_rate: u32,
    ) -> Self {
        let mut session = Session::new("Default Session".to_string());
        session.global_settings.sample_rate = sample_rate;

        // Create a default bank and cue for the hierarchy
        let mut default_bank = crate::Bank::new(0, "Default Bank".to_string(), crate::LoadPriority::Essential);
        let default_cue = crate::Cue::new(0, "Default Cue".to_string(), sample_rate);
        default_bank.add_cue(default_cue);
        session.add_bank(default_bank);
        session.load_bank(0).unwrap();

        let mut engine = Self {
            receiver,
            sender,
            asset_manager: AssetManager::new(),
            session,
            current_cue_id: Some((0, 0)),
            is_playing: false,
        };

        // Send initial session update so DAW shows the default bank immediately
        engine.send_session_update();
        engine
    }

    /// Get the current active cue
    fn get_current_cue(&mut self) -> Option<&mut crate::Cue> {
        if let Some((bank_id, cue_id)) = self.current_cue_id {
            self.session.get_bank_mut(bank_id)?.get_cue_mut(cue_id)
        } else {
            None
        }
    }

    /// Send session update to UI
    fn send_session_update(&mut self) {
        let session_info = SessionInfo::from(&self.session);
        let _ = self.sender.push(UIEvent::SessionUpdated(session_info));
    }

    fn load_project_file(&mut self, path: std::path::PathBuf) -> Result<(), String> {
        let data = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
        // Basic structural parse matching file_format::project::model::Project
        // We avoid depending directly on the file_format crate here to keep engine lean; if allowed we could import it instead.
    let _version = json.get("version").cloned().unwrap_or(serde_json::json!({"major":1,"minor":0}));
        let session_json = json.get("session").ok_or("missing session")?;
        let sample_rate = session_json.get("sample_rate").and_then(|v| v.as_u64()).unwrap_or(self.session.global_settings.sample_rate as u64) as u32;
        self.session.global_settings.sample_rate = sample_rate;
        self.session.banks.clear();
    if let Some(banks) = session_json.get("banks").and_then(|v| v.as_array()) {
            for (bank_index, bank_val) in banks.iter().enumerate() {
                let name = bank_val.get("name").and_then(|v| v.as_str()).unwrap_or("Bank").to_string();
                let mut bank = crate::Bank::new(bank_index as u64, name, crate::LoadPriority::Essential);
                if let Some(cues) = bank_val.get("cues").and_then(|v| v.as_array()) {
                    for (cue_index, cue_val) in cues.iter().enumerate() {
                        let cue_name = cue_val.get("name").and_then(|v| v.as_str()).unwrap_or("Cue").to_string();
                        let mut cue = crate::Cue::new(cue_index as u64, cue_name, sample_rate);
                        cue.loop_enabled = cue_val.get("loop_enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                        cue.loop_start = cue_val.get("loop_start").and_then(|v| v.as_u64()).unwrap_or(0);
                        cue.loop_end = cue_val.get("loop_end").and_then(|v| v.as_u64()).unwrap_or(0);
                        if let Some(layers) = cue_val.get("layers").and_then(|v| v.as_array()) {
                            for (layer_index, layer_val) in layers.iter().enumerate() {
                                let layer_name = layer_val.get("name")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("Layer {}", layer_index));
                                let mut layer = crate::layer::Layer::new(layer_index as u64, layer_name);
                                if let Some(vol) = layer_val.get("volume").and_then(|v| v.as_f64()) { layer.volume = vol as f32; }
                                if let Some(pan) = layer_val.get("pan").and_then(|v| v.as_f64()) { layer.pan = pan as f32; }
                                if let Some(mute) = layer_val.get("mute").and_then(|v| v.as_bool()) { layer.mute = mute; }
                                if let Some(solo) = layer_val.get("solo").and_then(|v| v.as_bool()) { layer.solo = solo; }
                                if let Some(elements) = layer_val.get("elements").and_then(|v| v.as_array()) {
                                    for (element_index, element_val) in elements.iter().enumerate() {
                                        let element_name = element_val.get("name").and_then(|v| v.as_str()).unwrap_or("Element").to_string();
                                        let start_time = element_val.get("start_time_samples").and_then(|v| v.as_u64()).unwrap_or(0);
                                        let duration = element_val.get("duration_samples").and_then(|v| v.as_u64()).unwrap_or(0);
                                        // behavior -> element_type mapping
                                        let element_type = match element_val.get("behavior").and_then(|v| v.get("type")).and_then(|v| v.as_str()).or_else(|| element_val.get("behavior").and_then(|v| v.as_str())) {
                                            Some("RoundRobin") => crate::element::ElementType::RoundRobin,
                                            Some("Random") => crate::element::ElementType::Random,
                                            Some("Conditional") => crate::element::ElementType::Conditional,
                                            Some("Crossfade") => crate::element::ElementType::Crossfade,
                                            _ => crate::element::ElementType::Sequential,
                                        };
                                        let mut element = crate::element::Element::new(element_index as u64, layer.id, element_type, element_name, start_time, duration);
                                        if let Some(clips) = element_val.get("clips").and_then(|v| v.as_array()) {
                                            for clip_val in clips.iter() {
                                                let asset_path = clip_val.get("asset_path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                                let element_offset = clip_val.get("element_offset_samples").and_then(|v| v.as_u64()).unwrap_or(0);
                                                // Defer actual audio loading; create message later? For now, just store placeholder.
                                                // We'll load lazily when user triggers playback/import; skip adding clip without asset.
                                                if !asset_path.is_empty() {
                                                    // Use asset manager to load synchronously here (non-RT context) so runtime mixing sees clips.
                                                    if let Ok(shared) = self.asset_manager.get_or_load(&asset_path) {
                                                        let source_rate = shared.source.get_format().sample_rate;
                                                        let target_rate = sample_rate;
                                                        let source_channels = shared.source.get_format().channels as usize;
                                                        let resampler = rubato::SincFixedIn::<f32>::new(
                                                            target_rate as f64 / source_rate as f64,
                                                            2.0,
                                                            rubato::SincInterpolationParameters {
                                                                sinc_len: 256,
                                                                f_cutoff: 0.95,
                                                                interpolation: rubato::SincInterpolationType::Linear,
                                                                oversampling_factor: 256,
                                                                window: rubato::WindowFunction::BlackmanHarris2,
                                                            },
                                                            1024,
                                                            source_channels,
                                                        ).map_err(|e| e.to_string())?;
                                                        let clip_id = cue.next_clip_id();
                                                        element.clips.push(crate::element::SoundClip { id: clip_id, element_id: element.id, asset_id: asset_path.clone(), shared_data: shared.clone(), element_offset_samples: element_offset, resampler, resampled_buffer: Vec::new(), input_frames_consumed: 0, output_frames_consumed: 0 });
                                                    }
                                                }
                                            }
                                        }
                                        layer.add_element(element);
                                    }
                                }
                                cue.layers.push(layer);
                            }
                        }
                        bank.add_cue(cue);
                    }
                }
                self.session.add_bank(bank);
            }
        }
        self.session.project_path = Some(path);
        // Load all banks by default
        for bank_id in self.session.banks.keys().cloned().collect::<Vec<_>>() { let _ = self.session.load_bank(bank_id); }
        // Select first cue as current
        if let Some(first_bank_id) = self.session.banks.keys().min().cloned() {
            if let Some(bank) = self.session.get_bank(first_bank_id) {
                if let Some(first_cue_id) = bank.cues.keys().min().cloned() { self.current_cue_id = Some((first_bank_id, first_cue_id)); }
            }
        }
        Ok(())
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
        // Handle incoming messages
        let mut needs_clip_update = false;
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
                    if let Some(cue) = self.get_current_cue() { cue.pause(); }
                }
                EngineMessage::Stop => {
                    self.is_playing = false;
                    if let Some(cue) = self.get_current_cue() { cue.stop(); }
                    // Immediately notify UI so playhead jumps visually to start.
                    let _ = self.sender.push(UIEvent::UpdatePlayhead(0));
                    needs_clip_update = true;
                }
                EngineMessage::AddLayerToCue { bank_id, cue_id } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        if let Some(cue) = bank.cues.get_mut(&cue_id) {
                            let new_layer_id = cue.next_layer_id();
                            cue.layers.push(crate::layer::Layer::new(new_layer_id, format!("Layer {}", cue.layers.len())));
                        }
                    }
                    self.send_session_update();
                }
                EngineMessage::AddElementToCue { bank_id, cue_id, layer_id, element_type, name, start_time_samples, duration_samples } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        if let Some(cue) = bank.cues.get_mut(&cue_id) {
                            let new_element_id = cue.next_element_id();
                            if let Some(layer) = cue.layers.iter_mut().find(|l| l.id == layer_id) {
                                layer.elements.push(crate::element::Element::new(
                                    new_element_id,
                                    layer_id,
                                    element_type,
                                    name,
                                    start_time_samples,
                                    duration_samples,
                                ));
                            }
                        }
                    }
                    self.send_session_update();
                }
                EngineMessage::LoadSound { element_id, asset_id, element_offset_samples } => {
                    // Load outside of cue borrow to avoid double mutable borrow
                    let loaded = self.asset_manager.get_or_load(&asset_id);
                    if let Ok(shared_data) = loaded {
                        if let Some(cue) = self.get_current_cue() {
                            let source_rate = shared_data.source.get_format().sample_rate;
                            let target_rate = cue.sample_rate;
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
                            let new_id = cue.next_clip_id();
                            for layer in cue.layers.iter_mut() {
                                if let Some(element) = layer.elements.iter_mut().find(|e| e.id == element_id) {
                                    element.add_clip(SoundClip { id: new_id, element_id, asset_id: asset_id.clone(), shared_data: shared_data.clone(), element_offset_samples, resampler, resampled_buffer: Vec::new(), input_frames_consumed: 0, output_frames_consumed: 0 });
                                    break;
                                }
                            }
                            needs_clip_update = true;
                        }
                    } else if let Err(e) = loaded { eprintln!("Error loading sound: {}", e); }
                }
                EngineMessage::MoveClip { clip_id, new_element_offset_samples, new_element_id } => {
                    if let Some(cue) = self.get_current_cue() {
                        let mut clip_to_move = None;
                        for layer in cue.layers.iter_mut() {
                            for element in layer.elements.iter_mut() {
                                if let Some(index) = element.clips.iter().position(|c| c.id == clip_id) {
                                    clip_to_move = Some(element.clips.remove(index));
                                    break;
                                }
                            }
                            if clip_to_move.is_some() { break; }
                        }
                        if let Some(mut clip) = clip_to_move {
                            for layer in cue.layers.iter_mut() {
                                if let Some(el) = layer.elements.iter_mut().find(|e| e.id == new_element_id) {
                                    clip.element_offset_samples = new_element_offset_samples;
                                    clip.element_id = new_element_id;
                                    el.clips.push(clip);
                                    break;
                                }
                            }
                        }
                        needs_clip_update = true;
                    }
                }
                EngineMessage::Seek(position) => {
                    // Perform seek in its own scope to release mutable borrow before pushing event
                    let new_playhead = if let Some(cue) = self.get_current_cue() {
                        cue.seek(position);
                        for layer in cue.layers.iter_mut() {
                            for element in layer.elements.iter_mut() {
                                for clip in element.clips.iter_mut() {
                                    clip.output_frames_consumed = 0;
                                    clip.resampled_buffer.iter_mut().for_each(|ch| ch.clear());
                                    let source_rate = clip.shared_data.source.get_format().sample_rate;
                                    let target_rate = cue.sample_rate;
                                    let ratio = target_rate as f64 / source_rate as f64;
                                    let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                                    let clip_absolute_start = element.start_time_samples + clip.element_offset_samples;
                                    if position < clip_absolute_start { clip.input_frames_consumed = 0; }
                                    else {
                                        let position_within_clip_output = position - clip_absolute_start;
                                        let position_within_clip_input = (position_within_clip_output as f64 / ratio).round() as usize;
                                        clip.input_frames_consumed = clip_input_len.min(position_within_clip_input);
                                    }
                                }
                            }
                        }
                        Some(cue.playhead)
                    } else { None };
                    if let Some(ph) = new_playhead { let _ = self.sender.push(UIEvent::UpdatePlayhead(ph)); }
                }
                EngineMessage::DeleteClip(clip_id) => {
                    if let Some(cue) = self.get_current_cue() {
                        for layer in cue.layers.iter_mut() { for element in layer.elements.iter_mut() { element.remove_clip(clip_id); } }
                        needs_clip_update = true;
                    }
                }
                EngineMessage::DeleteElementInCue { bank_id, cue_id, element_id } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) { if let Some(cue) = bank.cues.get_mut(&cue_id) { for layer in cue.layers.iter_mut() { layer.elements.retain(|e| e.id != element_id); } } }
                    self.send_session_update();
                }
                EngineMessage::DuplicateElementInCue { bank_id, cue_id, element_id } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) { if let Some(cue) = bank.cues.get_mut(&cue_id) {
                        let new_element_id = cue.next_element_id();
                        for layer in cue.layers.iter_mut() { if let Some(element) = layer.elements.iter().find(|e| e.id == element_id) {
                            let new_element = crate::element::Element {
                                id: new_element_id,
                                layer_id: element.layer_id,
                                element_type: element.element_type,
                                name: format!("{} Copy", element.name),
                                clips: Vec::new(),
                                start_time_samples: element.start_time_samples,
                                duration_samples: element.duration_samples,
                                current_index: 0,
                                last_playhead: 0,
                                loop_count: 0,
                                clip_weights: Vec::new(),
                                last_random_index: None,
                                active_mix: [(0,0.0);4],
                                active_mix_len: 0,
                                compiled_conditional: None,
                            };
                            layer.elements.push(new_element);
                            break;
                        }}
                    }}
                    self.send_session_update();
                }
                EngineMessage::MoveElementInCue { bank_id, cue_id, element_id, new_layer_id, new_start_time_samples, new_duration_samples } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) { if let Some(cue) = bank.cues.get_mut(&cue_id) {
                        let mut element_to_move = None;
                        for layer in cue.layers.iter_mut() { if let Some(pos) = layer.elements.iter().position(|e| e.id == element_id) { element_to_move = Some(layer.elements.remove(pos)); break; } }
                        if let Some(mut element) = element_to_move { element.layer_id = new_layer_id; element.start_time_samples = new_start_time_samples; element.duration_samples = new_duration_samples; if let Some(target) = cue.layers.iter_mut().find(|l| l.id == new_layer_id) { target.elements.push(element); } }
                    }}
                    self.send_session_update();
                }
                EngineMessage::SetElementTypeInCue { bank_id, cue_id, element_id, element_type } => {
                    if let Some(bank) = self.session.get_bank_mut(bank_id) { if let Some(cue) = bank.cues.get_mut(&cue_id) { for layer in cue.layers.iter_mut() { if let Some(element) = layer.elements.iter_mut().find(|e| e.id == element_id) { element.element_type = element_type; break; } } } }
                    self.send_session_update();
                }
                EngineMessage::CreateBank { name, load_priority } => {
                    let bank_id = self.session.banks.len() as u64;
                    let bank = crate::Bank::new(bank_id, name, load_priority);
                    self.session.add_bank(bank);
                    self.send_session_update();
                }
                EngineMessage::LoadBank(bank_id) => { if self.session.load_bank(bank_id).is_ok() { let _ = self.sender.push(UIEvent::BankLoaded(bank_id)); self.send_session_update(); } }
                EngineMessage::UnloadBank(bank_id) => { if self.session.unload_bank(bank_id).is_ok() { let _ = self.sender.push(UIEvent::BankUnloaded(bank_id)); self.send_session_update(); } }
                EngineMessage::DeleteBank(bank_id) => { if self.session.remove_bank(bank_id).is_ok() { self.send_session_update(); } }
                EngineMessage::RenameBank { bank_id, new_name } => { if let Some(bank) = self.session.get_bank_mut(bank_id) { bank.name = new_name; self.send_session_update(); } }
                EngineMessage::CreateCue { bank_id, name } => {
                    let sample_rate = self.session.global_settings.sample_rate; // copy to avoid borrow conflict
                    if let Some(bank) = self.session.get_bank_mut(bank_id) {
                        let cue_id = bank.cues.len() as u64;
                        let cue = crate::Cue::new(cue_id, name, sample_rate);
                        bank.add_cue(cue);
                        self.send_session_update();
                    }
                }
                EngineMessage::SelectCue { bank_id, cue_id } => { self.current_cue_id = Some((bank_id, cue_id)); self.send_session_update(); }
                EngineMessage::DeleteCue { bank_id, cue_id } => { if let Some(bank) = self.session.get_bank_mut(bank_id) { bank.remove_cue(cue_id); self.send_session_update(); } }
                EngineMessage::SetLoopEnabled { enabled } => { if let Some(cue) = self.get_current_cue() { cue.loop_enabled = enabled; } }
                EngineMessage::SetLoopRange { start, end } => {
                    if let Some(cue) = self.get_current_cue() {
                        let min_len = (cue.sample_rate as f32 * 0.01) as u64; // 10ms minimum
                        let s = start;
                        let mut e = end.max(s + 1);
                        if e - s < min_len { e = s + min_len; }
                        cue.loop_start = s;
                        cue.loop_end = e;
                    }
                }
                EngineMessage::SaveProject { path } => {
                    self.session.project_path = Some(path.clone());
                    self.send_session_update();
                }
                EngineMessage::LoadProject { path } => {
                    if let Err(e) = self.load_project_file(path.clone()) { eprintln!("Load project failed: {e}"); } else { self.send_session_update(); }
                }
                EngineMessage::NewProject { name, sample_rate } => {
                    let sr = sample_rate.unwrap_or(self.session.global_settings.sample_rate);
                    self.session = Session::new(name);
                    self.session.global_settings.sample_rate = sr;
                    // Empty default bank + cue like initial state
                    let mut default_bank = crate::Bank::new(0, "Default Bank".to_string(), crate::LoadPriority::Essential);
                    let default_cue = crate::Cue::new(0, "Default Cue".to_string(), sr);
                    default_bank.add_cue(default_cue);
                    self.session.add_bank(default_bank);
                    let _ = self.session.load_bank(0);
                    self.current_cue_id = Some((0,0));
                    self.send_session_update();
                }
            }
        }

        if needs_clip_update { self.send_clips_update(); }

        for s in data.iter_mut() { *s = 0.0; }
        if !self.is_playing { let _ = self.sender.push(UIEvent::VolumeUpdate { master: 0.0, clips: HashMap::new(), elements: HashMap::new(), layers: HashMap::new() }); return; }

        let output_channels = 2;
        let frames_to_process = data.len() / output_channels;
        let (cue_playhead, cue_sr) = if let Some(cue) = self.get_current_cue() { (cue.playhead, cue.sample_rate) } else { (0, self.session.global_settings.sample_rate) };
        let block_start_time = cue_playhead;
        let block_end_time = block_start_time + frames_to_process as u64;

        let mut clip_volumes = HashMap::new();
        let mut element_volumes = HashMap::new();
        let mut layer_volumes = HashMap::new();

        if let Some(cue) = self.get_current_cue() {
            for layer in cue.layers.iter_mut() {
                let mut layer_sum_sq = 0.0;
                let mut layer_samples_count = 0;
                for element in layer.elements.iter_mut() {
                    let mut element_sum_sq = 0.0;
                    let mut element_samples_count = 0;
                    let mix_len = element.prepare_mix_set(cue.playhead) as usize;
                    for mi in 0..mix_len {
                        let (clip_index_u16, weight) = element.active_mix[mi];
                        let clip_index = clip_index_u16 as usize;
                        if clip_index >= element.clips.len() { continue; }
                        let clip = &mut element.clips[clip_index];
                        let mut clip_sum_sq = 0.0; let mut clip_samples_count = 0;
                        let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                        if clip.input_frames_consumed >= clip_input_len && clip.resampled_buffer.is_empty() { continue; }
                        let ratio = clip.shared_data.source.get_format().sample_rate as f64 / cue_sr as f64;
                        let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                        let clip_start_time = element.start_time_samples + clip.element_offset_samples;
                        let clip_end_time = clip_start_time + clip_output_len;
                        if clip_start_time >= block_end_time || clip_end_time <= block_start_time { continue; }
                        let max_frames = clip.resampler.output_frames_max();
                        let mut temp_resampler_output = vec![vec![0.0; max_frames]; output_channels];
                        let offset_in_block = if clip_start_time > block_start_time { (clip_start_time - block_start_time) as usize } else { 0 };
                        let frames_to_generate = frames_to_process - offset_in_block; if frames_to_generate == 0 { continue; }
                        let mut frames_mixed = 0;
                        let buffered_frames = if clip.resampled_buffer.is_empty() { 0 } else { clip.resampled_buffer[0].len() };
                        if buffered_frames > 0 {
                            let frames_to_copy = (buffered_frames - clip.output_frames_consumed).min(frames_to_generate);
                            for i in 0..frames_to_copy { for ch in 0..output_channels { let sc = if clip.resampled_buffer.len()==1 {0} else {ch}; let mut sample = clip.resampled_buffer[sc][clip.output_frames_consumed + i]; if mix_len>1 { sample *= weight; } data[(offset_in_block + i)*output_channels + ch] += sample; clip_sum_sq += sample*sample; } }
                            clip_samples_count += frames_to_copy * output_channels; frames_mixed += frames_to_copy; clip.output_frames_consumed += frames_to_copy; if clip.output_frames_consumed == buffered_frames { clip.resampled_buffer.iter_mut().for_each(|c| c.clear()); clip.output_frames_consumed = 0; }
                        }
                        if frames_mixed < frames_to_generate {
                            let input_slices: Vec<&[f32]> = clip.shared_data.resampler_input.iter().map(|ch| if clip.input_frames_consumed < ch.len() { &ch[clip.input_frames_consumed..] } else { &[] }).collect();
                            let frames_available = input_slices.get(0).map_or(0, |s| s.len());
                            let frames_needed = clip.resampler.input_frames_next();
                            if frames_available >= frames_needed {
                                let (input_consumed, output_written) = clip.resampler.process_into_buffer(&input_slices, &mut temp_resampler_output, None).unwrap();
                                clip.input_frames_consumed += input_consumed;
                                if output_written > 0 {
                                    let frames_to_copy_now = (frames_to_generate - frames_mixed).min(output_written);
                                    for i in 0..frames_to_copy_now { for ch in 0..output_channels { let sc = if temp_resampler_output.len()==1 {0} else {ch}; let mut sample = temp_resampler_output[sc][i]; if mix_len>1 { sample *= weight; } data[(offset_in_block + frames_mixed + i)*output_channels + ch] += sample; clip_sum_sq += sample*sample; } }
                                    clip_samples_count += frames_to_copy_now * output_channels;
                                    if output_written > frames_to_copy_now {
                                        let leftover = output_written - frames_to_copy_now;
                                        if clip.resampled_buffer.is_empty() { clip.resampled_buffer = vec![Vec::with_capacity(leftover); output_channels]; }
                                        for ch in 0..output_channels { let sc = if temp_resampler_output.len()==1 {0} else {ch}; clip.resampled_buffer[ch].extend_from_slice(&temp_resampler_output[sc][frames_to_copy_now..output_written]); }
                                    }
                                }
                            }
                        }
                        if clip_samples_count > 0 { let rms = (clip_sum_sq / clip_samples_count as f32).sqrt(); clip_volumes.insert(clip.id, rms); element_sum_sq += clip_sum_sq; element_samples_count += clip_samples_count; }
                    }
                    if element_samples_count > 0 { let rms = (element_sum_sq / element_samples_count as f32).sqrt(); element_volumes.insert(element.id, rms); layer_sum_sq += element_sum_sq; layer_samples_count += element_samples_count; }
                }
                if layer_samples_count > 0 { let rms = (layer_sum_sq / layer_samples_count as f32).sqrt(); layer_volumes.insert(layer.id, rms); }
            }
        }

        let master_sum_sq: f32 = data.iter().map(|s| s*s).sum();
        let master_rms = (master_sum_sq / data.len() as f32).sqrt();
    let (loop_enabled, loop_start, loop_end) = if let Some(cue) = self.get_current_cue() { (cue.loop_enabled, cue.loop_start, cue.loop_end) } else { (false,0,0) };
    let updated_playhead = if let Some(cue) = self.get_current_cue() {
        cue.playhead += frames_to_process as u64;
        if loop_enabled && loop_end > loop_start && cue.playhead >= loop_end {
            let span = loop_end - loop_start;
            let overshoot = cue.playhead - loop_end;
            cue.playhead = loop_start + overshoot.min(span - 1);
            let wrapped_playhead = cue.playhead;
            let cue_sr_now = cue.sample_rate;
            for layer in cue.layers.iter_mut() {
                for element in layer.elements.iter_mut() {
                    element.reset_to_position(wrapped_playhead);
                    element.retime_clips_for_playhead(wrapped_playhead, cue_sr_now);
                }
            }
        }
        Some(cue.playhead)
    } else { None };
    if let Some(ph) = updated_playhead { let _ = self.sender.push(UIEvent::UpdatePlayhead(ph)); }
        let _ = self.sender.push(UIEvent::VolumeUpdate { master: master_rms, clips: clip_volumes, elements: element_volumes, layers: layer_volumes });
    }

    fn send_clips_update(&mut self) {
        if let Some(cue) = self.get_current_cue() {
            let layers_info: Vec<LayerInfo> = cue.layers.iter().map(|layer| {
                let elements_info = layer.elements.iter().map(|element| {
                    let clips_info = element.clips.iter().map(|clip| {
                        let clip_input_len = clip.shared_data.resampler_input.get(0).map_or(0, |ch| ch.len());
                        let ratio = clip.shared_data.source.get_format().sample_rate as f64 / cue.sample_rate as f64;
                        let clip_output_len = (clip_input_len as f64 / ratio).ceil() as u64;
                        ClipInfo { id: clip.id, element_id: clip.element_id, asset_id: clip.asset_id.clone(), name: clip.shared_data.source.get_name().to_string(), element_offset_samples: clip.element_offset_samples, length_samples: clip_output_len }
                    }).collect();
                    ElementInfo { id: element.id, layer_id: element.layer_id, element_type: element.element_type, name: element.name.clone(), clips: clips_info, start_time_samples: element.start_time_samples, duration_samples: element.duration_samples }
                }).collect();
                LayerInfo { id: layer.id, name: layer.name.clone(), elements: elements_info, volume: layer.volume, pan: layer.pan, mute: layer.mute, solo: layer.solo }
            }).collect();
            let _ = self.sender.push(UIEvent::CueUpdated(layers_info));
        }
    }
}

#[derive(Debug)]
pub enum EngineMessage {
    Play,
    Pause,
    Stop,
    AddLayerToCue { bank_id: BankId, cue_id: CueId },
    AddElementToCue { bank_id: BankId, cue_id: CueId, layer_id: u64, element_type: ElementType, name: String, start_time_samples: u64, duration_samples: u64 },
    MoveElementInCue { bank_id: BankId, cue_id: CueId, element_id: u64, new_layer_id: u64, new_start_time_samples: u64, new_duration_samples: u64 },
    SetElementTypeInCue { bank_id: BankId, cue_id: CueId, element_id: u64, element_type: ElementType },
    LoadSound { element_id: u64, asset_id: String, element_offset_samples: u64 },
    MoveClip { clip_id: u64, new_element_offset_samples: u64, new_element_id: u64 },
    Seek(u64),
    DeleteClip(u64),
    DeleteElementInCue { bank_id: BankId, cue_id: CueId, element_id: u64 },
    DuplicateElementInCue { bank_id: BankId, cue_id: CueId, element_id: u64 },
    CreateBank { name: String, load_priority: crate::LoadPriority },
    LoadBank(BankId),
    UnloadBank(BankId),
    DeleteBank(BankId),
    RenameBank { bank_id: BankId, new_name: String },
    CreateCue { bank_id: BankId, name: String },
    SelectCue { bank_id: BankId, cue_id: CueId },
    DeleteCue { bank_id: BankId, cue_id: CueId },
    SetLoopEnabled { enabled: bool },
    SetLoopRange { start: u64, end: u64 },
    SaveProject { path: std::path::PathBuf },
    LoadProject { path: std::path::PathBuf },
    NewProject { name: String, sample_rate: Option<u32> },
}
