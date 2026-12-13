use cpal::traits::{DeviceTrait, HostTrait};
use ringbuf::HeapRb;
use ringbuf::traits::Split;

pub mod assets;
mod dsp;
mod effect_node;
pub mod engine;
pub mod export;
mod graph;
pub mod handle;
pub mod live;
mod voice;

// The editable model: session → banks → cues → layers → elements → clips.
pub mod bank;
pub mod cue;
pub mod element;
pub mod layer;
pub mod session;

pub use assets::{AssetLoader, AudioData};
pub use bank::{Bank, BankId, BankInfo, LoadPriority};
pub use cue::{
    Beat, Cue, CueId, CueInfo, CueRule, Enter, EnterAt, ExitAt, Jump, JumpAt, JumpTo, Leave,
    Marker, ParamCondition, SfxSettings, StingerAt, StingerSettings, TempoMarker, VoiceSteal,
    beats, nearest_beat,
};
pub use element::{Clip, ClipInfo, CmpOp, CrossfadeCurve, Element, ElementInfo, ElementType};
pub use engine::AudioEngine;
pub use export::{LoadedExport, load_export, session_from_export};
pub use graph::ElementActivity;
pub use handle::{AudioEngineHandle, EngineMessage, PastedElement, PlayOptions, UIEvent};
pub use layer::{Effect, EffectKind, Follow, Layer, LayerId, LayerInfo, VolumeCurve, volume_or};
pub use session::{
    Bus, BusId, DEFAULT_MUSIC_BUS, DEFAULT_SFX_BUS, Ducking, GlobalSettings, MAX_BUSES, NamedState,
    ParameterDef, ParameterInfo, Session, SessionId, SessionInfo, StateGroup, StateVoice,
    default_buses, linear_to_perceptual, perceptual_to_linear, unique_name,
};
pub use voice::{MAIN_VOICE, VoiceId};

/// Sample rate used when no audio output device is available.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Starts the audio engine on a new thread and returns a handle to it.
///
/// Never fails: if no audio output can be opened the engine runs without one and sends
/// `UIEvent::OutputUnavailable`.
pub fn start_audio_engine() -> AudioEngineHandle {
    // Without a usable device the engine runs silently (see `AudioEngine::run`), so fall
    // back to a common rate/layout instead of failing.
    let host = cpal::default_host();
    let config = host
        .default_output_device()
        .and_then(|d| d.default_output_config().ok());
    let sample_rate = config
        .as_ref()
        .map_or(DEFAULT_SAMPLE_RATE, |c| c.sample_rate());
    let channels = config.as_ref().map_or(2, |c| c.channels() as usize);

    let (handle, engine) = create_engine(sample_rate, channels);
    std::thread::spawn(move || engine.run());
    handle
}

/// Create an engine and its handle without starting any thread or device. Drive the engine
/// yourself with [`AudioEngine::process_block`], e.g. to render offline or in tests.
pub fn create_engine(sample_rate: u32, output_channels: usize) -> (AudioEngineHandle, AudioEngine) {
    let (command_tx, command_rx) = HeapRb::new(2048).split();
    let (event_tx, event_rx) = HeapRb::new(8192).split();
    let (garbage_tx, garbage_rx) = HeapRb::new(handle::MAX_IN_FLIGHT).split();
    let engine = AudioEngine::new(
        command_rx,
        event_tx,
        garbage_tx,
        sample_rate,
        output_channels,
    );
    let handle = AudioEngineHandle::new(command_tx, event_rx, garbage_rx, sample_rate);
    (handle, engine)
}
