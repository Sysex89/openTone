use cpal::traits::{DeviceTrait, HostTrait};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};

// Core modules
pub mod asset_manager;
pub mod engine;
pub mod sound;

// New hierarchical modules
pub mod bank;
pub mod cue;
pub mod element;
pub mod layer;
pub mod session;

use asset_manager::AssetManager;
use element::SoundClip;
use engine::{AudioEngine, Garbage, UIEvent};

// Re-export engine messages for external use
pub use engine::EngineMessage;

// Re-export types from new modules
pub use bank::{Bank, BankCategory, BankId, BankInfo, LoadPriority};
pub use cue::{Cue, CueId, CueInfo, PlaybackState, TriggerParameters};
pub use element::{ClipInfo, ElementInfo, ElementType};
pub use layer::{Layer, LayerId, LayerInfo};
pub use session::{GlobalSettings, Session, SessionId, SessionInfo};

/// Sample rate used when no audio output device is available.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Starts the audio engine on a new thread and returns a handle to it.
///
/// Never fails: if no audio output can be opened the engine runs without one and sends
/// `UIEvent::OutputUnavailable`.
pub fn start_audio_engine() -> AudioEngineHandle {
    let (tx, rx) = HeapRb::<EngineMessage>::new(1024).split();
    let (ui_tx, ui_rx) = HeapRb::<UIEvent>::new(4096).split();
    let (garbage_tx, garbage_rx) = HeapRb::<Garbage>::new(16).split();

    // Without a usable device the engine runs silently (see `AudioEngine::run`), so fall
    // back to a common rate/layout instead of failing.
    let host = cpal::default_host();
    let config = host
        .default_output_device()
        .and_then(|d| d.default_output_config().ok());
    let sample_rate = config
        .as_ref()
        .map_or(DEFAULT_SAMPLE_RATE, |c| c.sample_rate().0);
    let channels = config.as_ref().map_or(2, |c| c.channels() as usize);

    std::thread::spawn(move || {
        let engine = AudioEngine::new(rx, ui_tx, garbage_tx, sample_rate, channels);
        engine.run();
    });

    AudioEngineHandle {
        sender: tx,
        receiver: ui_rx,
        garbage: garbage_rx,
        assets: AssetManager::new(),
        sample_rate,
        is_playing: false,
    }
}

/// A handle to the audio engine, allowing the UI to send messages to it
/// and receive events from it.
///
/// Anything that touches the disk or builds large structures (loading audio, building
/// clips, building a whole session) happens here on the caller's thread; the results
/// are handed to the engine ready to play.
pub struct AudioEngineHandle {
    sender: HeapProducer<EngineMessage>,
    pub receiver: HeapConsumer<UIEvent>,
    garbage: HeapConsumer<Garbage>,
    assets: AssetManager,
    pub sample_rate: u32,
    is_playing: bool,
}

impl AudioEngineHandle {
    pub fn send(&mut self, message: EngineMessage) {
        // A little hacky, but we need to update the handle's state immediately
        // for the UI to feel responsive. The engine will have the final say.
        match message {
            EngineMessage::Play => self.is_playing = true,
            EngineMessage::Pause
            | EngineMessage::Stop
            | EngineMessage::SelectCue { .. }
            | EngineMessage::NewProject { .. }
            | EngineMessage::ReplaceSession { .. } => self.is_playing = false,
            _ => {}
        }

        if self.sender.push(message).is_err() {
            eprintln!("Failed to send message to audio engine");
        }
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.is_playing = playing;
    }

    /// Build a clip for `path` resampled to the engine rate. Loads (and caches) the audio.
    pub fn build_clip(
        &mut self,
        path: &str,
        element_offset_samples: u64,
    ) -> anyhow::Result<SoundClip> {
        let shared = self.assets.get_or_load(path)?;
        SoundClip::new(
            0,
            0,
            path.to_string(),
            shared,
            element_offset_samples,
            self.sample_rate,
        )
        .map_err(|e| anyhow::anyhow!("Failed to build clip for {path}: {e}"))
    }

    /// Load `path` and add it as a clip to an element of the given cue.
    pub fn load_clip(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        path: &str,
        element_offset_samples: u64,
    ) -> anyhow::Result<()> {
        let clip = self.build_clip(path, element_offset_samples)?;
        self.send(EngineMessage::AddClip {
            bank_id,
            cue_id,
            element_id,
            clip: Box::new(clip),
        });
        Ok(())
    }

    /// Replace the engine's session with one built on this thread (e.g. a loaded project).
    pub fn replace_session(&mut self, session: Session, active_cue: Option<(BankId, CueId)>) {
        self.send(EngineMessage::ReplaceSession {
            session: Box::new(session),
            active_cue,
        });
    }

    /// Free objects the engine has retired. Call regularly (e.g. once per UI frame).
    pub fn collect_garbage(&mut self) {
        while let Some(item) = self.garbage.pop() {
            drop(item);
        }
    }
}
