pub mod sound;
pub mod engine;

use self::engine::{AudioEngine, EngineMessage};
use cpal::traits::{DeviceTrait, HostTrait};
use ringbuf::{HeapProducer, HeapRb};
use std::thread;


/// The handle to the audio engine, used by the UI to send messages.
pub struct AudioEngineHandle {
    producer: HeapProducer<EngineMessage>,
}

impl AudioEngineHandle {
    pub fn send(&mut self, message: EngineMessage) {
        self.producer.push(message).unwrap();
    }
}

/// Starts the audio engine on a new thread.
/// Returns a handle for the UI to communicate with it.
pub fn start_audio_engine() -> AudioEngineHandle {
    let rb = HeapRb::<EngineMessage>::new(1024);
    let (producer, consumer) = rb.split();

    thread::spawn(move || {
        // We need to get the sample rate from the device to initialize the engine.
        let host = cpal::default_host();
        let device = host.default_output_device().expect("no output device available");
        let config = device.default_output_config().expect("no default output config");
        let sample_rate = config.sample_rate().0;

        let engine = AudioEngine::new(consumer, sample_rate);
        engine.run();
    });

    AudioEngineHandle { producer }
}
