use cpal::traits::{DeviceTrait, HostTrait};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};

pub mod engine;
pub mod sound;
pub mod asset_manager;

use engine::{AudioEngine, UIEvent};

// Re-export engine messages for external use
pub use engine::EngineMessage;

/// Information about a clip, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub id: u64,
    pub element_id: u64,
    pub asset_id: String,
    pub name: String,
    /// Start position of the clip relative to its containing element (in samples)
    pub element_offset_samples: u64,
    pub length_samples: u64,
}

/// Element types that define how clips within an element behave.
#[derive(Debug, Clone)]
pub enum ElementType {
    /// Plays clips in order every time the element loops
    Sequential,
    /// Plays clips in round robin order every time the element loops
    RoundRobin,
    /// Randomly selects clips for playback
    Random,
    /// Plays clips based on game state/parameters
    Conditional,
    /// Smoothly transitions between clips based on a modulating waveform
    Crossfade,
}

/// Information about an element, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct ElementInfo {
    pub id: u64,
    pub layer_id: u64,
    pub element_type: ElementType,
    pub name: String,
    pub clips: Vec<ClipInfo>,
    /// Start position of the element on the timeline in samples
    pub start_time_samples: u64,
    /// Duration of the element in samples (0 = auto-size based on clips)
    pub duration_samples: u64,
}

/// Information about a layer, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct LayerInfo {
    pub id: u64,
    pub elements: Vec<ElementInfo>,
}

/// Starts the audio engine on a new thread and returns a handle to it.
pub fn start_audio_engine() -> AudioEngineHandle {
    let (tx, rx) = HeapRb::<EngineMessage>::new(1024).split();
    let (ui_tx, ui_rx) = HeapRb::<UIEvent>::new(4096).split();

    let host = cpal::default_host();
    let device = host.default_output_device().expect("no output device available");
    let config = device.default_output_config().expect("no default output config");
    let sample_rate = config.sample_rate().0;

    std::thread::spawn(move || {
        let engine = AudioEngine::new(rx, ui_tx, sample_rate);
        engine.run();
    });

    AudioEngineHandle { sender: tx, receiver: ui_rx, sample_rate, is_playing: false }
}

/// A handle to the audio engine, allowing the UI to send messages to it
/// and receive events from it.
pub struct AudioEngineHandle {
    sender: HeapProducer<EngineMessage>,
    pub receiver: HeapConsumer<UIEvent>,
    pub sample_rate: u32,
    is_playing: bool,
}

impl AudioEngineHandle {
    pub fn send(&mut self, message: EngineMessage) {
        // A little hacky, but we need to update the handle's state immediately
        // for the UI to feel responsive. The engine will have the final say.
        match message {
            EngineMessage::Play => self.is_playing = true,
            EngineMessage::Pause => self.is_playing = false,
            EngineMessage::Stop => self.is_playing = false,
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
}
