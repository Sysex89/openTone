use cpal::traits::{DeviceTrait, HostTrait};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};

pub mod engine;
pub mod sound;
pub mod asset_manager;

use engine::{AudioEngine, EngineMessage, UIEvent};

/// Information about a clip, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct ClipInfo {
    pub id: u64,
    pub track_id: u64,
    pub asset_id: String,
    pub name: String,
    pub start_time_samples: u64,
    pub length_samples: u64,
}

/// Information about a track, sent to the UI for rendering.
#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub id: u64,
    pub clips: Vec<ClipInfo>,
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
