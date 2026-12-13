//! The audio thread.
//!
//! [`AudioEngine`] plays [`CueGraph`]s built by the engine handle and does nothing else: no
//! allocation, no freeing, no locks, no IO. Everything it needs arrives ready-made through
//! lock-free queues, and anything it is finished with goes back the same way to be freed on
//! the handle's side. `tests/realtime.rs` checks this with a counting allocator.
//!
//! It plays several [`Voice`]s at once and sums them: the music (the main voice, which the
//! transport drives and the editor shows), beds and stingers the game starts, and cues
//! ringing out or coming in during a change of cue.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use ringbuf::traits::{Consumer, Producer};
use ringbuf::{HeapCons, HeapProd};

use std::sync::Arc;

use crate::assets::AudioData;
use crate::element::CrossfadeCurve;
use crate::graph::{CueGraph, ElementActivity, RandomHistory, gain_smoothing};
use crate::session::MAX_BUSES;
use crate::voice::{MAIN_VOICE, Plan, Role, Step, StingerPlan, Voice, VoiceCtx, VoiceId, reaches};
use crate::{BankId, CueId};

/// Frames rendered per internal step. Larger device buffers are rendered in several steps,
/// so the mix buffers never need to grow.
pub const MAX_BLOCK_FRAMES: usize = 4096;

/// Most voices sounding at once (the music, beds, stingers, SFX, and cues ringing out or
/// coming in). Slots `0..MUSIC_VOICE_SLOTS` are protected from SFX so rapid SFX triggers
/// never drop music tails, pickups, beds, or stingers.
pub const MAX_VOICES: usize = 64;

/// Slots reserved from SFX (`0..MUSIC_VOICE_SLOTS`). SFX allocate only in
/// `MUSIC_VOICE_SLOTS..MAX_VOICES`.
pub const MUSIC_VOICE_SLOTS: usize = 16;

/// Stingers remembered, to refuse one of the same cue too soon after another.
const RECENT_STINGERS: usize = 8;

/// SFX cues remembered for per-cue cooldown enforcement (fixed-capacity, zero allocations).
const RECENT_SFX: usize = 32;

/// Remembered Random histories kept at most.
const HISTORIES: usize = 64;

/// Remembered cue exit playheads kept at most (for `EnterAt::ResumePosition`).
const RESUME_POSITIONS: usize = 64;

/// Fixed-capacity table remembering each cue's last exit playhead (zero audio-thread
/// allocations). Cleared on `Stop`, `StopAll`, or explicit `ClearResumePosition`.
struct ResumePositions {
    entries: [Option<((BankId, CueId), u64)>; RESUME_POSITIONS],
    next: usize,
}

impl ResumePositions {
    const fn new() -> Self {
        Self {
            entries: [None; RESUME_POSITIONS],
            next: 0,
        }
    }

    fn get(&self, key: (BankId, CueId)) -> Option<u64> {
        self.entries
            .iter()
            .flatten()
            .find(|&&(k, _)| k == key)
            .map(|&(_, pos)| pos)
    }

    fn save(&mut self, key: (BankId, CueId), position: u64) {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| e.is_some_and(|(k, _)| k == key))
        {
            *slot = Some((key, position));
        } else {
            self.entries[self.next] = Some((key, position));
            self.next = (self.next + 1) % RESUME_POSITIONS;
        }
    }

    fn clear_cue(&mut self, key: (BankId, CueId)) {
        for entry in &mut self.entries {
            if entry.is_some_and(|(k, _)| k == key) {
                *entry = None;
            }
        }
    }

    fn clear_all(&mut self) {
        self.entries = [None; RESUME_POSITIONS];
        self.next = 0;
    }
}

/// A remembered history's element: its cue and its ID.
type HistoryKey = ((BankId, CueId), u64);

/// Histories of Random elements that remember across plays, by cue and element, the oldest
/// replaced first when full.
struct Histories {
    entries: [Option<(HistoryKey, RandomHistory)>; HISTORIES],
    next: usize,
}

impl Histories {
    /// Give a graph newly starting its cue the histories its remembering elements left.
    fn restore(&self, graph: &mut CueGraph) {
        let cue = graph.key;
        for (key, history) in self.entries.iter().flatten() {
            if key.0 == cue {
                graph.restore(key.1, *history);
            }
        }
    }

    /// Keep the histories of a graph's remembering elements, for its cue's next play.
    fn save(&mut self, graph: &CueGraph) {
        let cue = graph.key;
        for (element, history) in graph.remembered() {
            let key = (cue, element);
            let slot = self
                .entries
                .iter()
                .position(|h| h.is_some_and(|(k, _)| k == key))
                .unwrap_or_else(|| {
                    let slot = self.next;
                    self.next = (self.next + 1) % HISTORIES;
                    slot
                });
            self.entries[slot] = Some((key, history));
        }
    }
}

/// Block size used to pace the engine when no audio device is available.
const NULL_OUTPUT_BLOCK_FRAMES: usize = 512;

/// Commands from the handle to the audio thread.
pub(crate) enum Command {
    /// Play this graph on the main voice. With `reset`, or when it is a different cue from
    /// the current one, the transport stops and rewinds; otherwise playback continues where
    /// it was.
    SetGraph {
        graph: Box<CueGraph>,
        reset: bool,
    },
    /// Change a voice's cue when it reaches its exit point (at once if it is not playing).
    Transition {
        voice: VoiceId,
        plan: Box<Plan>,
    },
    /// Start a voice playing a cue alongside the others.
    StartVoice {
        voice: VoiceId,
        graph: Box<CueGraph>,
        position: u64,
        resume: bool,
        fade_in: u64,
        curve: CrossfadeCurve,
    },
    /// Fade a voice out over `fade` frames and end it.
    StopVoice {
        voice: VoiceId,
        fade: u64,
        curve: CrossfadeCurve,
    },
    /// Play a stinger at the music's next moment for it (at once if there is none).
    PlayStinger(Box<StingerPlan>),
    /// Play a sound effect immediately, completely decoupled from the music transport.
    PlaySfx {
        voice: VoiceId,
        graph: Box<CueGraph>,
        bus: u8,
        pitch_ratio: f64,
        gain_scale: f32,
        pan_offset: f32,
        looping: Option<bool>,
        max_instances: u8,
        steal: crate::VoiceSteal,
        cooldown_frames: u64,
    },
    /// No cue is active.
    ClearGraph,
    Play,
    Pause,
    /// Pause and rewind the music to the start; beds and stingers end (SFX keep playing).
    Stop,
    /// Stop and end every voice including SFX (used on session replacement / new project).
    StopAll,
    Seek(u64),
    /// An engine parameter changed (see `CueGraph::set_param`).
    SetParam {
        id: u32,
        value: f32,
        /// Jump there instead of gliding at the parameter's speed.
        immediate: bool,
    },
    /// Play this sound from its start, alongside the cue and whatever the transport does,
    /// in place of any preview already playing.
    StartPreview {
        id: u64,
        audio: Arc<AudioData>,
    },
    StopPreview,
    /// Start a new pass of every element now, as if the loop had wrapped here.
    NextPass,
    /// The session's output settings changed.
    SetOutput {
        /// Linear gain of everything played.
        master_volume: f32,
        /// Length of the transport fade, in milliseconds.
        fade_ms: u32,
        duck: crate::session::Ducking,
    },
    /// Duck buses whose `ducks` flag is set, or let them come back up.
    Duck(bool),
    /// Update a mixer bus slot's gain and ducking flag.
    SetBus {
        slot: u8,
        /// Effective linear gain (`0.0` when muted).
        gain: f32,
        ducks: bool,
        /// Jump to `gain` immediately instead of smoothing (e.g. on session load).
        immediate: bool,
    },
    /// Clear remembered exit playhead(s) for `EnterAt::ResumePosition` (`None` clears all).
    ClearResumePosition(Option<(BankId, CueId)>),
}

impl Command {
    /// Whether it does the same whichever graph the music has: a newer graph may then be
    /// moved ahead of it.
    pub(crate) fn ignores_graph(&self) -> bool {
        matches!(
            self,
            Command::SetParam { .. }
                | Command::SetOutput { .. }
                | Command::Duck(_)
                | Command::SetBus { .. }
                | Command::ClearResumePosition(_)
                | Command::StartPreview { .. }
                | Command::StopPreview
                | Command::StopVoice { .. }
                | Command::PlaySfx { .. }
        )
    }
}

/// What the audio thread is done with, sent back to be freed by the handle.
pub(crate) enum Garbage {
    Graph(#[allow(dead_code)] Box<CueGraph>),
    Preview(Arc<AudioData>),
    /// What is left of a change of cue or a stinger once its cue has started (or been given
    /// up, its graph sent back separately).
    Plan(#[allow(dead_code)] Box<Plan>),
    Stinger(#[allow(dead_code)] Box<StingerPlan>),
}

/// A sound being auditioned.
struct PreviewVoice {
    id: u64,
    audio: Arc<AudioData>,
    /// Next frame to play.
    position: usize,
}

/// Events from the audio thread to the handle.
pub(crate) enum EngineEvent {
    Playhead(u64),
    /// The preview with this ID stopped: it ended, was stopped or was replaced.
    PreviewEnded(u64),
    /// The value the music reads for a parameter moved while gliding towards the value set;
    /// `moving` is false once it has arrived.
    Param {
        id: u32,
        value: f32,
        moving: bool,
    },
    /// An element of a cue changed what it is doing (see [`ElementActivity`]).
    Activity {
        cue: (BankId, CueId),
        element: u64,
        activity: ElementActivity,
    },
    /// Sent once, from `run`, if no audio output could be opened.
    OutputUnavailable(String),
    /// A voice's playhead reached a marker.
    Marker {
        voice: VoiceId,
        cue: (BankId, CueId),
        id: u64,
        position: u64,
    },
    /// A voice's loop wrapped from its end to its start.
    Looped {
        voice: VoiceId,
        cue: (BankId, CueId),
        from: u64,
        to: u64,
    },
    /// A jump region jumped.
    Jumped {
        voice: VoiceId,
        cue: (BankId, CueId),
        id: u64,
        from: u64,
        to: u64,
    },
    /// A voice's playhead passed the end of its cue's last element.
    CueEnded {
        voice: VoiceId,
        cue: (BankId, CueId),
    },
    /// A change of cue happened: the voice plays this cue now.
    CueChanged {
        voice: VoiceId,
        cue: (BankId, CueId),
        position: u64,
        /// The change's number (its plan's `seq`).
        seq: u64,
    },
    /// A voice started (a bed, a stinger, or a change of cue on a voice not playing).
    VoiceStarted {
        voice: VoiceId,
        cue: (BankId, CueId),
    },
    /// A voice ended (stopped, its cue over, or a stinger refused).
    VoiceEnded {
        voice: VoiceId,
    },
    /// A voice's playhead reached a beat of its cue's tempo map.
    Beat {
        voice: VoiceId,
        cue: (BankId, CueId),
        bar: u32,
        beat: u32,
        position: u64,
    },
    /// Where a voice other than the music has got to, after a block.
    VoicePlayhead {
        voice: VoiceId,
        position: u64,
    },
}

/// Per-bus audio-thread mix state (fixed-capacity, zero allocations).
#[derive(Clone, Copy, Debug)]
struct BusState {
    target: f32,
    gain: f32,
    ducks: bool,
}

impl BusState {
    const fn unity(ducks: bool) -> Self {
        Self {
            target: 1.0,
            gain: 1.0,
            ducks,
        }
    }
}

/// The engine as it runs on the audio thread.
pub struct AudioEngine {
    commands: HeapCons<Command>,
    events: HeapProd<EngineEvent>,
    garbage: HeapProd<Garbage>,
    voices: [Option<Voice>; MAX_VOICES],
    /// The waiting stinger, if any.
    stinger: Option<Box<StingerPlan>>,
    /// `(cue, frame)` of recent stingers, oldest replaced first.
    recent_stingers: [Option<((BankId, CueId), u64)>; RECENT_STINGERS],
    recent_next: usize,
    /// `(cue, frame)` of recent SFX triggers for cooldown checks.
    recent_sfx: [Option<((BankId, CueId), u64)>; RECENT_SFX],
    recent_sfx_next: usize,
    /// Frames rendered since the engine started.
    clock: u64,
    preview: Option<PreviewVoice>,
    sample_rate: u32,
    /// Number of interleaved channels in the device buffer.
    output_channels: usize,
    /// Stereo interleaved mix for music/beds/stingers, `MAX_BLOCK_FRAMES` long.
    mix: Box<[f32]>,
    /// Stereo interleaved mix for independent SFX voices (unaffected by transport fades).
    sfx_mix: Box<[f32]>,
    /// Whether any SFX voice wrote to `sfx_mix` during the current block.
    has_sfx: bool,
    /// One voice's mix, same size.
    voice_mix: Box<[f32]>,
    /// Per-layer scratch, same size as `mix`.
    bus: Box<[f32]>,
    /// Gain of the whole output: where it is heading, and where it is now (smoothed).
    master_target: f32,
    master_gain: f32,
    /// Length of the transport fade, in frames (0: none).
    fade_frames: u32,
    /// Gain of the voices: 1 while playing, falling to 0 while a command waits in
    /// `after_fade`, and rising again after it if voices still play. (Voices resuming fade
    /// in on their own, leaving any that played on alone.)
    fade_gain: f32,
    /// A command that would cut the music off (Stop, Pause, ClearGraph, or a graph that
    /// restarts the transport), held while it fades out. Later commands wait behind it.
    after_fade: Option<Command>,
    /// Histories of Random elements that remember across plays.
    histories: Histories,
    /// Remembered exit playheads per cue (for `EnterAt::ResumePosition`).
    resume_positions: ResumePositions,
    /// Gain of the music and beds for ducking: where it is now, where it is heading, how far
    /// it moves per frame going down and coming up, how far down it goes, and whether ducking
    /// is currently held on.
    duck_gain: f32,
    duck_target: f32,
    duck_down_step: f32,
    duck_up_step: f32,
    duck_depth: f32,
    ducked: bool,
    /// The ducking gain for each frame of the current block.
    duck_frames: Box<[f32]>,
    /// Whether ducking is active during this block.
    ducking_block: bool,
    /// Fixed-capacity mixer bus states (slot 0 = Music by default, slot 1 = SFX by default).
    buses: [BusState; MAX_BUSES],
    /// Pre-allocated per-block smoothed gain ramps for each bus (`MAX_BUSES * MAX_BLOCK_FRAMES`).
    bus_frames: Box<[f32]>,
    /// Whether each bus is smoothing its gain across frames during the current block.
    bus_smoothing: [bool; MAX_BUSES],
}

impl AudioEngine {
    pub(crate) fn new(
        commands: HeapCons<Command>,
        events: HeapProd<EngineEvent>,
        garbage: HeapProd<Garbage>,
        sample_rate: u32,
        output_channels: usize,
    ) -> Self {
        Self {
            commands,
            events,
            garbage,
            voices: std::array::from_fn(|_| None),
            stinger: None,
            recent_stingers: [None; RECENT_STINGERS],
            recent_next: 0,
            recent_sfx: [None; RECENT_SFX],
            recent_sfx_next: 0,
            clock: 0,
            preview: None,
            sample_rate,
            output_channels: output_channels.max(1),
            mix: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            sfx_mix: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            has_sfx: false,
            voice_mix: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            bus: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            master_target: 1.0,
            master_gain: 1.0,
            fade_frames: 0,
            fade_gain: 1.0,
            after_fade: None,
            histories: Histories {
                entries: [None; HISTORIES],
                next: 0,
            },
            resume_positions: ResumePositions::new(),
            duck_gain: 1.0,
            duck_target: 1.0,
            duck_down_step: 1.0,
            duck_up_step: 1.0,
            duck_depth: 1.0,
            ducked: false,
            duck_frames: vec![1.0; MAX_BLOCK_FRAMES].into(),
            ducking_block: false,
            buses: std::array::from_fn(|i| BusState::unity(i != 1)),
            bus_frames: vec![1.0; MAX_BUSES * MAX_BLOCK_FRAMES].into(),
            bus_smoothing: [false; MAX_BUSES],
        }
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
                let _ = engine
                    .events
                    .try_push(EngineEvent::OutputUnavailable(reason));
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
            cpal::SampleFormat::F32 => build_stream::<f32>(&device, config, handoff_rx),
            cpal::SampleFormat::F64 => build_stream::<f64>(&device, config, handoff_rx),
            cpal::SampleFormat::I16 => build_stream::<i16>(&device, config, handoff_rx),
            cpal::SampleFormat::I32 => build_stream::<i32>(&device, config, handoff_rx),
            cpal::SampleFormat::I8 => build_stream::<i8>(&device, config, handoff_rx),
            cpal::SampleFormat::U16 => build_stream::<u16>(&device, config, handoff_rx),
            cpal::SampleFormat::U8 => build_stream::<u8>(&device, config, handoff_rx),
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
        let rate = self.sample_rate.max(1);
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

    /// Render one block of interleaved f32 audio with `output_channels` channels. Call this
    /// yourself to render offline (see [`crate::create_engine`]).
    pub fn process_block(&mut self, data: &mut [f32]) {
        self.process_block_typed(data);
    }

    fn process_block_typed<T: Sample + FromSample<f32>>(&mut self, data: &mut [T]) {
        let mut playhead_moved = self.handle_commands();
        let channels = self.output_channels;
        for chunk in data.chunks_mut(MAX_BLOCK_FRAMES * channels) {
            let frames = chunk.len() / channels;
            playhead_moved |= self.render(frames);
            for (frame, mix) in chunk
                .chunks_exact_mut(channels)
                .zip(self.mix.as_chunks::<2>().0)
            {
                if channels == 1 {
                    frame[0] = T::from_sample(0.5 * (mix[0] + mix[1]));
                } else {
                    frame[0] = T::from_sample(mix[0]);
                    frame[1] = T::from_sample(mix[1]);
                    for s in &mut frame[2..] {
                        *s = T::EQUILIBRIUM;
                    }
                }
            }
        }
        if playhead_moved {
            let playhead = self.main().map_or(0, |v| v.playhead);
            let _ = self.events.try_push(EngineEvent::Playhead(playhead));
        }
    }

    /// Slot of the voice with ID `id`.
    fn slot_of(&self, id: VoiceId) -> Option<usize> {
        self.voices
            .iter()
            .position(|v| v.as_ref().is_some_and(|v| v.id == Some(id)))
    }

    fn main(&self) -> Option<&Voice> {
        self.slot_of(MAIN_VOICE)
            .and_then(|i| self.voices[i].as_ref())
    }

    fn free_slot(&self) -> Option<usize> {
        self.voices.iter().position(Option::is_none)
    }

    /// Free voice slot within the dedicated SFX pool (`MUSIC_VOICE_SLOTS..MAX_VOICES`),
    /// leaving slots `0..MUSIC_VOICE_SLOTS` strictly reserved for music/beds/pickups/tails.
    fn free_sfx_slot(&self) -> Option<usize> {
        self.voices[MUSIC_VOICE_SLOTS..]
            .iter()
            .position(Option::is_none)
            .map(|i| i + MUSIC_VOICE_SLOTS)
    }

    /// Whether the music is playing.
    fn music_playing(&self) -> bool {
        self.main().is_some_and(|v| v.playing)
    }

    /// Apply queued commands. Returns whether the playhead moved.
    fn handle_commands(&mut self) -> bool {
        let mut moved = false;
        while self.after_fade.is_none() {
            let Some(command) = self.commands.try_pop() else {
                break;
            };
            if self.fades_out(&command) {
                self.after_fade = Some(command);
            } else {
                moved |= self.execute(command);
            }
        }
        moved
    }

    /// Whether `command` would cut off music that is sounding, so must wait for it to fade.
    fn fades_out(&self, command: &Command) -> bool {
        if !self
            .main()
            .is_some_and(|v| v.playing && self.fade_frames > 0)
        {
            return false;
        }
        match command {
            Command::Stop | Command::Pause | Command::ClearGraph => true,
            // A graph of another cue without a reset is stale and will be dropped.
            Command::SetGraph { reset, .. } => *reset,
            _ => false,
        }
    }

    /// Carry out a command now. Returns whether the playhead moved.
    fn execute(&mut self, command: Command) -> bool {
        match command {
            Command::SetGraph { graph, reset } => self.set_graph(graph, reset),
            Command::Transition { voice, plan } => self.transition(voice, plan),
            Command::StartVoice {
                voice,
                graph,
                position,
                resume,
                fade_in,
                curve,
            } => {
                let pos = if resume {
                    self.resume_positions.get(graph.key).unwrap_or(0)
                } else {
                    position
                };
                self.start_voice(voice, graph, pos, fade_in, curve);
                false
            }
            Command::StopVoice { voice, fade, curve } => {
                self.stop_voice(voice, fade, curve);
                false
            }
            Command::PlayStinger(plan) => {
                self.queue_stinger(plan);
                false
            }
            Command::PlaySfx {
                voice,
                graph,
                bus,
                pitch_ratio,
                gain_scale,
                pan_offset,
                looping,
                max_instances,
                steal,
                cooldown_frames,
            } => {
                self.start_sfx(
                    voice,
                    graph,
                    bus,
                    pitch_ratio,
                    gain_scale,
                    pan_offset,
                    looping,
                    max_instances,
                    steal,
                    cooldown_frames,
                );
                false
            }
            Command::ClearGraph => {
                self.clear_graph();
                true
            }
            Command::Play => {
                self.play();
                false
            }
            Command::Pause => {
                self.pause();
                false
            }
            Command::Stop => {
                self.stop();
                true
            }
            Command::StopAll => {
                self.stop_all();
                true
            }
            Command::Seek(position) => {
                self.seek(position);
                true
            }
            Command::SetParam {
                id,
                value,
                immediate,
            } => {
                self.set_param(id, value, immediate);
                false
            }
            Command::StartPreview { id, audio } => {
                self.end_preview();
                self.preview = Some(PreviewVoice {
                    id,
                    audio,
                    position: 0,
                });
                false
            }
            Command::StopPreview => {
                self.end_preview();
                false
            }
            Command::SetOutput {
                master_volume,
                fade_ms,
                duck,
            } => {
                self.set_output(master_volume, fade_ms, duck);
                false
            }
            Command::Duck(on) => {
                self.ducked = on;
                self.duck_target = if on { self.duck_depth } else { 1.0 };
                false
            }
            Command::SetBus {
                slot,
                gain,
                ducks,
                immediate,
            } => {
                let idx = (slot as usize).min(MAX_BUSES - 1);
                let target = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
                self.buses[idx].target = target;
                self.buses[idx].ducks = ducks;
                if immediate {
                    self.buses[idx].gain = target;
                }
                false
            }
            Command::ClearResumePosition(cue) => {
                match cue {
                    Some(key) => self.resume_positions.clear_cue(key),
                    None => self.resume_positions.clear_all(),
                }
                false
            }
            Command::NextPass => {
                self.next_pass();
                false
            }
        }
    }

    /// Put `graph` on the main voice (see [`Command::SetGraph`]). Returns whether the
    /// playhead moved.
    fn set_graph(&mut self, mut graph: Box<CueGraph>, reset: bool) -> bool {
        let Some(slot) = self.slot_of(MAIN_VOICE) else {
            self.first_graph(graph);
            return true;
        };
        let same_cue = self.voices[slot]
            .as_ref()
            .is_some_and(|v| v.graph.key == graph.key);
        if !reset && !same_cue {
            // An edit of the cue played before a change of cue, sent before the
            // handle heard of the change: it no longer applies.
            self.retire(graph);
            return false;
        }
        let mut moved = false;
        if reset || !same_cue {
            self.refuse_stinger();
            self.cancel_pending(slot);
            self.forget_activity(slot);
            self.settle_params(slot);
            graph.reset();
            // What the graph it replaces played first, for the new one to carry on.
            if let Some(old) = &self.voices[slot] {
                self.histories.save(&old.graph);
            }
            self.histories.restore(&mut graph);
            let voice = self.voices[slot].as_mut().expect("main voice");
            voice.playing = false;
            voice.jumped(0);
            moved = true;
        } else if let Some(voice) = &mut self.voices[slot] {
            graph.adopt_state(&mut voice.graph);
            if !voice.playing {
                graph.settle_gains();
            }
        }
        let voice = self.voices[slot].as_mut().expect("main voice");
        voice.bus = graph.bus;
        let old = std::mem::replace(&mut voice.graph, graph);
        self.retire(old);
        moved
    }

    /// The first graph: the music, stopped at the start.
    fn first_graph(&mut self, graph: Box<CueGraph>) {
        match self.free_slot() {
            Some(slot) => {
                let mut voice = Voice::new(
                    Some(MAIN_VOICE),
                    Role::Cue,
                    graph,
                    0,
                    0,
                    CrossfadeCurve::Linear,
                );
                voice.playing = false;
                self.install(slot, voice);
            }
            None => self.retire(graph),
        }
    }

    /// Change voice `id`'s cue at its exit point, or now if it is not playing. Returns
    /// whether the playhead moved.
    fn transition(&mut self, id: VoiceId, plan: Box<Plan>) -> bool {
        let playing = self.slot_of(id).filter(|&i| {
            self.voices[i]
                .as_ref()
                .is_some_and(|v| v.playing && v.role == Role::Cue)
        });
        let Some(slot) = playing else {
            // A voice alongside the music that has ended (its change crossed with its end,
            // as when a bridge plays through before the handle hears it began) stays ended:
            // only `Command::StartVoice` starts one.
            if id != MAIN_VOICE && self.slot_of(id).is_none() {
                self.retire_plan(plan);
                return false;
            }
            // Not playing: start the cue at its entry, as the voice.
            return self.start_now(id, plan);
        };
        // Wait for the exit point; a newer change replaces an older one.
        self.cancel_pending(slot);
        if let Some(voice) = self.voices[slot].as_mut() {
            voice.pending = Some(plan);
        }
        false
    }

    /// Start voice `id` playing `graph` alongside the others, if there is a free slot.
    fn start_voice(
        &mut self,
        id: VoiceId,
        graph: Box<CueGraph>,
        position: u64,
        fade_in: u64,
        curve: CrossfadeCurve,
    ) {
        let Some(slot) = self.free_slot() else {
            self.retire(graph);
            report(&mut self.events, EngineEvent::VoiceEnded { voice: id });
            return;
        };
        let key = graph.key;
        let mut voice = Voice::new(Some(id), Role::Cue, graph, position, fade_in, curve);
        self.copy_params(&mut voice);
        self.install(slot, voice);
        report(
            &mut self.events,
            EngineEvent::VoiceStarted {
                voice: id,
                cue: key,
            },
        );
    }

    /// Fade voice `id` out over `fade` frames and end it.
    fn stop_voice(&mut self, id: VoiceId, fade: u64, curve: CrossfadeCurve) {
        let Some(slot) = self.slot_of(id) else {
            return;
        };
        self.cancel_pending(slot);
        if let Some(voice) = self.voices[slot].as_mut() {
            voice.release(fade, curve);
        }
        if self.voices[slot].as_ref().is_some_and(|v| v.finished()) {
            self.end_voice(slot);
        }
    }

    /// Play a stinger at the music's next moment for it, or now if the music will reach
    /// none.
    fn queue_stinger(&mut self, plan: Box<StingerPlan>) {
        let waits = self
            .main()
            .filter(|v| v.playing)
            .is_some_and(|v| reaches(&plan.points, &v.graph, v.playhead));
        if !waits {
            self.start_stinger(plan, 0);
        } else {
            // A newer stinger replaces an older one still waiting.
            self.refuse_stinger();
            self.stinger = Some(plan);
        }
    }

    /// Refuse the waiting stinger, if any: the music it was waiting on has stopped.
    fn refuse_stinger(&mut self) {
        if let Some(plan) = self.stinger.take() {
            report(
                &mut self.events,
                EngineEvent::VoiceEnded { voice: plan.voice },
            );
            self.drop_stinger(plan);
        }
    }

    /// The music has changed cue: the waiting stinger's moments were the old cue's, so it
    /// starts now (`at` frames into the block), as it would with nothing to wait for.
    /// Returns the slot it started in, if it did.
    fn release_stinger(&mut self, at: usize) -> Option<usize> {
        let plan = self.stinger.take()?;
        self.start_stinger(plan, at)
    }

    /// No cue is active: the music ends.
    fn clear_graph(&mut self) {
        self.refuse_stinger();
        if let Some(slot) = self.slot_of(MAIN_VOICE) {
            self.cancel_pending(slot);
            self.forget_activity(slot);
            self.settle_params(slot);
            self.remove_voice(slot);
        }
    }

    fn play(&mut self) {
        let music = self.slot_of(MAIN_VOICE);
        let stopped = music
            .and_then(|i| self.voices[i].as_ref())
            .is_some_and(|v| !v.playing);
        if let Some(slot) = music.filter(|_| stopped) {
            // Mix and parameter changes made while stopped take effect at once, not
            // as a fade or a glide.
            if let Some(voice) = self.voices[slot].as_mut() {
                voice.graph.settle_gains();
            }
            self.settle_params(slot);
            // Resuming partway through fades in; starting from the top keeps the
            // opening attack. Only the music: a bed playing on is left alone.
            if let Some(voice) = self.voices[slot].as_mut() {
                if voice.playhead > 0 {
                    voice.fade_in_from_here(self.fade_frames as u64);
                }
                voice.playing = true;
            }
        }
        // Voices the transport paused (and faded out) go on too, fading back in.
        let fade = self.fade_frames as u64;
        for voice in self.voices.iter_mut().flatten().filter(|v| v.paused) {
            voice.paused = false;
            voice.playing = true;
            voice.fade_in_from_here(fade);
        }
    }

    fn pause(&mut self) {
        for voice in self
            .voices
            .iter_mut()
            .flatten()
            .filter(|v| v.playing && v.role != Role::Sfx)
        {
            voice.playing = false;
            voice.paused = voice.id != Some(MAIN_VOICE);
        }
    }

    /// Pause and rewind the music to the start; beds and stingers end, while independent SFX
    /// keep playing.
    fn stop(&mut self) {
        self.refuse_stinger();
        self.resume_positions.clear_all();
        for slot in 0..MAX_VOICES {
            let Some(voice) = &self.voices[slot] else {
                continue;
            };
            if voice.id == Some(MAIN_VOICE) {
                self.rewind_music(slot);
            } else if voice.role != Role::Sfx {
                self.end_voice(slot);
            }
        }
    }

    /// Stop every voice including SFX and reset cooldown history (session replacement).
    fn stop_all(&mut self) {
        self.refuse_stinger();
        self.resume_positions.clear_all();
        self.recent_stingers = [None; RECENT_STINGERS];
        self.recent_sfx = [None; RECENT_SFX];
        for slot in 0..MAX_VOICES {
            let Some(voice) = &self.voices[slot] else {
                continue;
            };
            if voice.id == Some(MAIN_VOICE) {
                self.rewind_music(slot);
            } else {
                self.end_voice(slot);
            }
        }
    }

    /// Stop the music in `slot` and put it back at the start.
    fn rewind_music(&mut self, slot: usize) {
        self.cancel_pending(slot);
        self.forget_activity(slot);
        self.settle_params(slot);
        if let Some(voice) = self.voices[slot].as_mut() {
            voice.playing = false;
            voice.jumped(0);
            // Remembering elements carry on from where they were.
            self.histories.save(&voice.graph);
            voice.graph.reset();
            self.histories.restore(&mut voice.graph);
        }
    }

    /// Move the music's playhead to `position`.
    fn seek(&mut self, position: u64) {
        if let Some(slot) = self.slot_of(MAIN_VOICE) {
            self.recall_entering(slot);
        }
        if let Some(slot) = self.slot_of(MAIN_VOICE)
            && let Some(voice) = self.voices[slot].as_mut()
        {
            voice.jumped(position);
            let key = voice.graph.key;
            let events = &mut self.events;
            voice.graph.seek(position, &mut |element, activity| {
                report_activity(events, key, element, activity)
            });
        }
    }

    /// Set an engine parameter on every voice.
    fn set_param(&mut self, id: u32, value: f32, immediate: bool) {
        // Every voice reads the same parameters; only the music reports them.
        for voice in self.voices.iter_mut().flatten() {
            let is_music = voice.id == Some(MAIN_VOICE);
            let at_once = immediate || !voice.playing;
            let events = &mut self.events;
            voice
                .graph
                .set_param(id, value, at_once, &mut |id, value, moving| {
                    if is_music {
                        report_param(events, id, value, moving)
                    }
                });
        }
    }

    /// Take on the session's output settings.
    fn set_output(&mut self, master_volume: f32, fade_ms: u32, duck: crate::session::Ducking) {
        self.master_target = master_volume.max(0.0);
        // Longer than can be counted (a day, at 48 kHz) is the longest that can.
        let frames = fade_ms as u64 * self.sample_rate as u64 / 1000;
        self.fade_frames = u32::try_from(frames).unwrap_or(u32::MAX);
        let rate = self.sample_rate as u64;
        let frames = |ms: u32| (ms as u64 * rate / 1000).max(1) as f32;
        let depth_db = if duck.depth_db.is_nan() {
            0.0
        } else {
            duck.depth_db.min(0.0)
        };
        let depth = 10f32.powf(depth_db / 20.0);
        let span = 1.0 - depth;
        self.duck_down_step = if span > 0.0 {
            span / frames(duck.attack_ms)
        } else {
            1.0 / frames(duck.attack_ms)
        };
        let up_span = span.max(1.0 - self.duck_gain);
        self.duck_up_step = if up_span > 0.0 {
            up_span / frames(duck.release_ms)
        } else {
            1.0 / frames(duck.release_ms)
        };
        self.duck_depth = depth;
        self.duck_target = if self.ducked { depth } else { 1.0 };
    }

    /// Start a new pass of every element of the music now.
    fn next_pass(&mut self) {
        if let Some(slot) = self.slot_of(MAIN_VOICE)
            && let Some(voice) = self.voices[slot].as_mut()
        {
            let key = voice.graph.key;
            let events = &mut self.events;
            voice
                .graph
                .next_pass(voice.playhead, &mut |element, activity| {
                    report_activity(events, key, element, activity)
                });
        }
    }

    /// Start a change of cue's cue at once as voice `id` (which is not playing), in place of
    /// whatever that voice was.
    fn start_now(&mut self, id: VoiceId, mut plan: Box<Plan>) -> bool {
        let Some(graph) = plan.graph.take() else {
            self.retire_plan(plan);
            return false;
        };
        let old = self.slot_of(id);
        let old_cue = old
            .and_then(|i| self.voices[i].as_ref())
            .map(|v| (v.graph.key, v.playhead));
        let left_at = old_cue.map_or(0, |(_, pos)| pos);
        if let Some((old_key, old_pos)) = old_cue
            && old_key != graph.key
        {
            self.resume_positions.save(old_key, old_pos);
        }
        let position = match plan.entry {
            crate::voice::EntryPlan::Position(p) => p,
            crate::voice::EntryPlan::SamePosition => left_at,
            crate::voice::EntryPlan::ResumePosition => {
                self.resume_positions.get(graph.key).unwrap_or(0)
            }
        };
        if let Some(slot) = old {
            self.cancel_pending(slot);
            self.forget_activity(slot);
            self.settle_params(slot);
        }
        let key = graph.key;
        let mut voice = Voice::new(
            Some(id),
            Role::Cue,
            graph,
            position,
            plan.fade_in,
            plan.fade_in_curve,
        );
        self.copy_params(&mut voice);
        if let Some(slot) = old {
            self.remove_voice(slot);
        }
        let Some(slot) = self.free_slot() else {
            self.retire(voice.graph);
            self.retire_plan(plan);
            return false;
        };
        self.install(slot, voice);
        if id == MAIN_VOICE {
            self.release_stinger(0);
        }
        let seq = plan.seq;
        self.retire_plan(plan);
        report(
            &mut self.events,
            EngineEvent::CueChanged {
                voice: id,
                cue: key,
                position,
                seq,
            },
        );
        true
    }

    /// Start a stinger now (`at` frames into the block), unless one of its cue played too
    /// recently. Returns the slot installed into, if it started.
    fn start_stinger(&mut self, mut plan: Box<StingerPlan>, at: usize) -> Option<usize> {
        let now = self.clock + at as u64;
        let key = plan.graph.as_ref().map(|g| g.key);
        let too_soon = key.is_some_and(|key| {
            self.recent_stingers
                .iter()
                .flatten()
                .any(|&(cue, frame)| cue == key && now.saturating_sub(frame) < plan.not_within)
        });
        let slot = self.free_slot();
        match (plan.graph.take(), slot) {
            (Some(graph), Some(slot)) if !too_soon => {
                let key = graph.key;
                let mut voice = Voice::new(
                    Some(plan.voice),
                    Role::Stinger,
                    graph,
                    0,
                    0,
                    CrossfadeCurve::Linear,
                );
                voice.delay = at;
                self.copy_params(&mut voice);
                self.install(slot, voice);
                self.recent_stingers[self.recent_next] = Some((key, now));
                self.recent_next = (self.recent_next + 1) % RECENT_STINGERS;
                report(
                    &mut self.events,
                    EngineEvent::VoiceStarted {
                        voice: plan.voice,
                        cue: key,
                    },
                );
                let _ = self.garbage.try_push(Garbage::Stinger(plan));
                Some(slot)
            }
            (graph, _) => {
                plan.graph = graph;
                report(
                    &mut self.events,
                    EngineEvent::VoiceEnded { voice: plan.voice },
                );
                self.drop_stinger(plan);
                None
            }
        }
    }

    /// Give up a stinger: its graph and the rest go back separately.
    fn drop_stinger(&mut self, mut plan: Box<StingerPlan>) {
        if let Some(graph) = plan.graph.take() {
            self.retire(graph);
        }
        let _ = self.garbage.try_push(Garbage::Stinger(plan));
    }

    /// Trigger an independent SFX voice, enforcing per-cue cooldown, per-cue `max_instances`,
    /// voice stealing (`Oldest` / `Quietest` / `Reject`), and dedicated SFX pool bounds.
    #[allow(clippy::too_many_arguments)]
    fn start_sfx(
        &mut self,
        id: VoiceId,
        graph: Box<CueGraph>,
        bus: u8,
        pitch_ratio: f64,
        gain_scale: f32,
        pan_offset: f32,
        looping: Option<bool>,
        max_instances: u8,
        steal: crate::VoiceSteal,
        cooldown_frames: u64,
    ) {
        let key = graph.key;
        let now = self.clock;
        if cooldown_frames > 0
            && self
                .recent_sfx
                .iter()
                .flatten()
                .any(|&(cue, frame)| cue == key && now.saturating_sub(frame) < cooldown_frames)
        {
            self.retire(graph);
            report(&mut self.events, EngineEvent::VoiceEnded { voice: id });
            return;
        }

        // Enforce per-cue max_instances first.
        let mut slot_to_use: Option<usize> = None;
        if max_instances > 0 {
            let count = self.voices[MUSIC_VOICE_SLOTS..]
                .iter()
                .flatten()
                .filter(|v| v.role == Role::Sfx && v.graph.key == key)
                .count();
            if count >= max_instances as usize {
                let Some(victim) = self.pick_sfx_victim(Some(key), steal) else {
                    self.retire(graph);
                    report(&mut self.events, EngineEvent::VoiceEnded { voice: id });
                    return;
                };
                self.end_voice(victim);
                slot_to_use = Some(victim);
            }
        }

        // Allocate within the dedicated SFX pool (or steal an SFX slot if full).
        let slot = match slot_to_use.or_else(|| self.free_sfx_slot()) {
            Some(slot) => slot,
            None => match self.pick_sfx_victim(None, steal) {
                Some(victim) => {
                    self.end_voice(victim);
                    victim
                }
                None => {
                    self.retire(graph);
                    report(&mut self.events, EngineEvent::VoiceEnded { voice: id });
                    return;
                }
            },
        };

        let mut voice = Voice::new(Some(id), Role::Sfx, graph, 0, 0, CrossfadeCurve::Linear);
        voice.bus = bus.min((MAX_BUSES - 1) as u8);
        voice.pitch_ratio = pitch_ratio;
        voice.gain_scale = gain_scale;
        voice.pan_offset = pan_offset;
        voice.looping_override = looping;
        voice.started_at = now;
        self.copy_params(&mut voice);
        self.install(slot, voice);

        // Update cooldown table (in-place if cue already tracked, else ring-buffer).
        if let Some(entry) = self
            .recent_sfx
            .iter_mut()
            .find(|e| e.is_some_and(|(cue, _)| cue == key))
        {
            *entry = Some((key, now));
        } else {
            self.recent_sfx[self.recent_sfx_next] = Some((key, now));
            self.recent_sfx_next = (self.recent_sfx_next + 1) % RECENT_SFX;
        }

        report(
            &mut self.events,
            EngineEvent::VoiceStarted {
                voice: id,
                cue: key,
            },
        );
    }

    /// Pick an SFX slot in `MUSIC_VOICE_SLOTS..MAX_VOICES` to steal according to `steal`,
    /// optionally restricted to instances of `only_cue`.
    fn pick_sfx_victim(
        &self,
        only_cue: Option<(BankId, CueId)>,
        steal: crate::VoiceSteal,
    ) -> Option<usize> {
        if steal == crate::VoiceSteal::Reject {
            return None;
        }
        let candidates = self.voices[MUSIC_VOICE_SLOTS..]
            .iter()
            .enumerate()
            .filter_map(|(offset, v)| {
                let voice = v.as_ref()?;
                if voice.role != Role::Sfx {
                    return None;
                }
                if only_cue.is_some_and(|k| voice.graph.key != k) {
                    return None;
                }
                Some((offset + MUSIC_VOICE_SLOTS, voice))
            });
        match steal {
            crate::VoiceSteal::Reject => None,
            crate::VoiceSteal::Oldest => candidates
                .min_by_key(|&(_, v)| (v.started_at, v.id.unwrap_or(u32::MAX)))
                .map(|(slot, _)| slot),
            crate::VoiceSteal::Quietest => candidates
                .min_by(|&(_, a), &(_, b)| {
                    let la = a.gain_scale * self.buses[a.bus as usize].gain;
                    let lb = b.gain_scale * self.buses[b.bus as usize].gain;
                    la.total_cmp(&lb)
                        .then_with(|| a.started_at.cmp(&b.started_at))
                })
                .map(|(slot, _)| slot),
        }
    }

    /// Give a new voice the parameters' values as the music reads them now.
    fn copy_params(&self, voice: &mut Voice) {
        if let Some(music) = self.main() {
            voice.graph.adopt_params(&music.graph);
        }
    }

    /// Give up the change of cue waiting on the voice in `slot`, and stop the voice that had
    /// come in early for it.
    /// Take back the voice that came in early for the pickup of the change of cue pending on
    /// the voice in `slot`, its graph back in the plan: the playhead jumps, and the pickup
    /// starts again (in step with it) as the exit point comes near.
    fn recall_entering(&mut self, slot: usize) {
        let Some(entering) = self.voices[slot].as_mut().and_then(|v| v.entering.take()) else {
            return;
        };
        let Some(voice) = self.voices[entering].take() else {
            return;
        };
        let plan = self.voices[slot]
            .as_mut()
            .and_then(|v| v.pending.as_mut())
            .filter(|plan| plan.graph.is_none());
        match plan {
            Some(plan) => plan.graph = Some(voice.graph),
            None => self.retire(voice.graph),
        }
    }

    fn cancel_pending(&mut self, slot: usize) {
        let Some(voice) = self.voices[slot].as_mut() else {
            return;
        };
        let (plan, entering) = voice.cancel_pending();
        if let Some(plan) = plan {
            self.retire_plan(plan);
        }
        if let Some(entering) = entering {
            self.remove_voice(entering);
        }
    }

    /// End the voice in `slot`, reporting it if the game knows it.
    fn end_voice(&mut self, slot: usize) {
        if let Some(id) = self.voices[slot].as_ref().and_then(|v| v.id)
            && id != MAIN_VOICE
        {
            report(&mut self.events, EngineEvent::VoiceEnded { voice: id });
        }
        self.cancel_pending(slot);
        self.remove_voice(slot);
    }

    /// Empty `slot`, sending its graph back.
    fn remove_voice(&mut self, slot: usize) {
        if let Some(mut voice) = self.voices[slot].take() {
            if let Some(entering) = voice.entering.take() {
                self.remove_voice(entering);
            }
            if let Some(plan) = voice.pending.take() {
                self.retire_plan(plan);
            }
            self.retire(voice.graph);
        }
    }

    /// Put `voice` in `slot`, carrying on its remembering Random elements' histories.
    fn install(&mut self, slot: usize, mut voice: Voice) {
        self.histories.restore(&mut voice.graph);
        self.voices[slot] = Some(voice);
    }

    /// Hand a graph back to the handle to be freed off the audio thread.
    fn retire(&mut self, graph: Box<CueGraph>) {
        self.histories.save(&graph);
        // The handle never has more things in flight than this queue holds, so this push
        // cannot fail; if it somehow did, freeing here is a glitch, not a leak.
        let _ = self.garbage.try_push(Garbage::Graph(graph));
    }

    /// Hand a change of cue back: its graph (if it never started) and the rest separately,
    /// as the handle counts them.
    fn retire_plan(&mut self, mut plan: Box<Plan>) {
        if let Some(graph) = plan.graph.take() {
            self.retire(graph);
        }
        let _ = self.garbage.try_push(Garbage::Plan(plan));
    }

    /// Render `frames` (at most `MAX_BLOCK_FRAMES`) into `self.mix`: the voices if playing,
    /// then any preview on top. Returns whether the playhead moved.
    fn render(&mut self, frames: usize) -> bool {
        self.mix[..frames * 2].fill(0.0);
        self.has_sfx = false;
        let mut moved = self.render_voices(frames);
        self.apply_fade(frames);
        if self.has_sfx {
            for (dst, &src) in self.mix[..frames * 2]
                .iter_mut()
                .zip(&self.sfx_mix[..frames * 2])
            {
                *dst += src;
            }
        }
        self.render_preview(frames);
        self.apply_master(frames);
        self.clock += frames as u64;
        if self.fade_gain == 0.0
            && let Some(command) = self.after_fade.take()
        {
            // Faded out: carry out what was waiting, then whatever queued up behind it.
            moved |= self.execute(command);
            // Nothing left sounding on the transport to bring back up: ready at full for what
            // starts next (music played from the top keeps its attack).
            if !self
                .voices
                .iter()
                .flatten()
                .any(|v| v.playing && v.role != Role::Sfx)
            {
                self.fade_gain = 1.0;
            }
            moved |= self.handle_commands();
        }
        moved
    }

    /// Work out the ducking gain for each frame of the block.
    fn plan_ducking(&mut self, frames: usize) {
        self.ducking_block = self.duck_gain != 1.0 || self.duck_target != 1.0;
        if !self.ducking_block {
            return;
        }
        let (target, mut gain) = (self.duck_target, self.duck_gain);
        for slot in &mut self.duck_frames[..frames] {
            gain = if gain > target {
                (gain - self.duck_down_step).max(target)
            } else {
                (gain + self.duck_up_step).min(target)
            };
            *slot = gain;
        }
        self.duck_gain = gain;
    }

    /// Advance per-bus gain smoothing once for the block.
    fn plan_buses(&mut self, frames: usize) {
        let alpha = gain_smoothing(self.sample_rate);
        for b in 0..MAX_BUSES {
            let state = &mut self.buses[b];
            if (state.gain - state.target).abs() < 1e-6 {
                state.gain = state.target;
                self.bus_smoothing[b] = false;
                continue;
            }
            self.bus_smoothing[b] = true;
            let mut gain = state.gain;
            let target = state.target;
            let ramp = &mut self.bus_frames[b * MAX_BLOCK_FRAMES..b * MAX_BLOCK_FRAMES + frames];
            for slot in ramp.iter_mut() {
                gain += (target - gain) * alpha;
                *slot = gain;
            }
            if (gain - target).abs() < 1e-6 {
                gain = target;
            }
            state.gain = gain;
        }
    }

    /// Render every playing voice into the mix. Returns whether the music played.
    fn render_voices(&mut self, frames: usize) -> bool {
        let music_played = self.music_playing();
        self.plan_ducking(frames);
        self.plan_buses(frames);
        // Parameters move once a block, before anything reads them.
        for slot in 0..MAX_VOICES {
            if let Some(voice) = self.voices[slot].as_mut().filter(|v| v.playing) {
                let is_main = voice.id == Some(MAIN_VOICE);
                let mut ctx = VoiceCtx {
                    events: &mut self.events,
                    bus: &mut self.bus,
                    sample_rate: self.sample_rate,
                    fade_frames: self.fade_frames as u64,
                    is_main,
                    free_slot: None,
                    stinger_points: None,
                    resume_position: 0,
                };
                voice.glide(frames, &mut ctx);
            }
        }
        // Voices started partway through the block are rendered in turn, after the others;
        // an entering voice after the one it enters for, which may hand over to it.
        let mut rendered = [false; MAX_VOICES];
        while let Some(slot) = (0..MAX_VOICES).find(|&i| {
            !rendered[i]
                && self.voices[i].as_ref().is_some_and(|v| v.playing)
                && !self.waits_for_its_exit(i, &rendered)
        }) {
            rendered[slot] = true;
            self.render_voice(slot, frames, &mut rendered);
        }
        for voice in self.voices.iter_mut().flatten() {
            voice.delay = 0;
            if let Some(id) = voice.id.filter(|&id| id != MAIN_VOICE && voice.playing) {
                report(
                    &mut self.events,
                    EngineEvent::VoicePlayhead {
                        voice: id,
                        position: voice.playhead,
                    },
                );
            }
        }
        music_played
    }

    /// Whether the voice in `slot` is entering for a voice not yet rendered in this block,
    /// whose exit point may come in it.
    fn waits_for_its_exit(&self, slot: usize, rendered: &[bool; MAX_VOICES]) -> bool {
        self.voices[slot]
            .as_ref()
            .is_some_and(|v| v.role == Role::Entering)
            && self.voices.iter().zip(rendered).any(|(v, &done)| {
                !done
                    && v.as_ref()
                        .is_some_and(|v| v.playing && v.entering == Some(slot))
            })
    }

    /// Render the voice in `slot` for the block and add it to the mix, acting on whatever
    /// stops it partway.
    fn render_voice(&mut self, slot: usize, frames: usize, rendered: &mut [bool; MAX_VOICES]) {
        self.voice_mix[..frames * 2].fill(0.0);
        let (bus, is_sfx) = self.voices[slot]
            .as_ref()
            .map_or((0, false), |v| (v.bus, v.role == Role::Sfx));
        let mut from = 0;
        // An entering voice plays its pickup up to the exit point, then takes over.
        let mut end = self.voices[slot]
            .as_ref()
            .and_then(|v| v.takes_over)
            .map_or(frames, |(_, at)| at.min(frames));
        loop {
            let free_slot = self.free_slot();
            let resume_position = self.voices[slot]
                .as_ref()
                .and_then(|v| v.pending.as_ref())
                .and_then(|p| p.graph.as_ref())
                .and_then(|g| self.resume_positions.get(g.key))
                .unwrap_or(0);
            let stinger = self.stinger.take();
            let Some(voice) = self.voices[slot].as_mut() else {
                self.stinger = stinger;
                break;
            };
            let is_main = voice.id == Some(MAIN_VOICE);
            let points = stinger.as_ref().filter(|_| is_main).map(|s| &s.points[..]);
            let mut ctx = VoiceCtx {
                events: &mut self.events,
                bus: &mut self.bus,
                sample_rate: self.sample_rate,
                fade_frames: self.fade_frames as u64,
                is_main,
                free_slot,
                stinger_points: points,
                resume_position,
            };
            let step = voice.render(&mut ctx, &mut self.voice_mix[..frames * 2], from, end);
            self.stinger = stinger;
            match step {
                Step::Done if end < frames => {
                    if let Some(voice) = self.voices[slot].as_mut()
                        && let Some((id, _)) = voice.takes_over.take()
                    {
                        voice.id = Some(id);
                        voice.role = Role::Cue;
                    }
                    from = end;
                    end = frames;
                }
                Step::Done => break,
                Step::Recall { at } => {
                    self.recall_entering(slot);
                    from = at;
                }
                Step::Spawn { at, voice } => {
                    if let Some(free) = free_slot {
                        let mut voice = voice;
                        self.copy_params(&mut voice);
                        self.install(free, voice);
                        if free != slot {
                            rendered[free] = false;
                        }
                    } else {
                        self.retire(voice.graph);
                    }
                    from = at;
                }
                Step::Handover {
                    at,
                    position,
                    entering,
                    voice,
                    plan,
                } => {
                    let seq = plan.seq;
                    self.retire_plan(plan);
                    let was_main = self.voices[slot]
                        .as_ref()
                        .is_some_and(|v| v.id == Some(MAIN_VOICE));
                    if let Some(installed) =
                        self.hand_over(slot, entering, voice, (position, seq), at, rendered)
                        && installed != slot
                    {
                        rendered[installed] = false;
                    }
                    if was_main
                        && let Some(installed) = self.release_stinger(at)
                        && installed != slot
                    {
                        rendered[installed] = false;
                    }
                    from = at;
                    if self.voices[slot].as_ref().is_some_and(|v| v.finished()) {
                        self.mix_voice(frames, bus, is_sfx);
                        self.remove_voice(slot);
                        return;
                    }
                }
                Step::Stinger { at } => {
                    if let Some(plan) = self.stinger.take()
                        && let Some(installed) = self.start_stinger(plan, at)
                        && installed != slot
                    {
                        rendered[installed] = false;
                    }
                    from = at;
                }
                Step::Ended => {
                    self.mix_voice(frames, bus, is_sfx);
                    self.end_voice(slot);
                    return;
                }
            }
        }
        self.mix_voice(frames, bus, is_sfx);
    }

    /// Add the voice just rendered to the mix (or `sfx_mix` for SFX voices), applying its bus
    /// gain (and ducking if its bus has `ducks` enabled and ducking is active).
    fn mix_voice(&mut self, frames: usize, bus_slot: u8, is_sfx: bool) {
        let idx = (bus_slot as usize).min(MAX_BUSES - 1);
        let bus = self.buses[idx];
        let smoothing = self.bus_smoothing[idx];
        if !smoothing && bus.gain == 0.0 {
            return;
        }
        let target_buf = if is_sfx {
            if !self.has_sfx {
                self.sfx_mix[..frames * 2].fill(0.0);
                self.has_sfx = true;
            }
            &mut self.sfx_mix[..frames * 2]
        } else {
            &mut self.mix[..frames * 2]
        };
        let apply_duck = bus.ducks && self.ducking_block;
        let mix = target_buf.as_chunks_mut::<2>().0;
        let voice = self.voice_mix[..frames * 2].as_chunks::<2>().0;
        let ramp = &self.bus_frames[idx * MAX_BLOCK_FRAMES..idx * MAX_BLOCK_FRAMES + frames];
        match (smoothing, apply_duck) {
            (true, true) => {
                for (((out, v), &bg), &dg) in mix
                    .iter_mut()
                    .zip(voice)
                    .zip(ramp)
                    .zip(&self.duck_frames[..frames])
                {
                    let g = bg * dg;
                    out[0] += v[0] * g;
                    out[1] += v[1] * g;
                }
            }
            (true, false) => {
                for ((out, v), &bg) in mix.iter_mut().zip(voice).zip(ramp) {
                    out[0] += v[0] * bg;
                    out[1] += v[1] * bg;
                }
            }
            (false, true) => {
                let bg = bus.gain;
                for ((out, v), &dg) in mix.iter_mut().zip(voice).zip(&self.duck_frames[..frames]) {
                    let g = bg * dg;
                    out[0] += v[0] * g;
                    out[1] += v[1] * g;
                }
            }
            (false, false) => {
                let bg = bus.gain;
                if (bg - 1.0).abs() < 1e-6 {
                    for (out, v) in mix.iter_mut().zip(voice) {
                        out[0] += v[0];
                        out[1] += v[1];
                    }
                } else {
                    for (out, v) in mix.iter_mut().zip(voice) {
                        out[0] += v[0] * bg;
                        out[1] += v[1] * bg;
                    }
                }
            }
        }
    }

    /// The voice in `slot` reached its exit point, `at` frames into the block: the entering
    /// voice (already in slot `entering`, or `voice` to start) takes its ID, and it rings out
    /// as a tail. An entering voice not yet `rendered` in this block takes the ID from `at`
    /// on, as it renders. Returns the slot of a newly installed voice, if one was created.
    fn hand_over(
        &mut self,
        slot: usize,
        entering: Option<usize>,
        voice: Option<Voice>,
        (position, seq): (u64, u64),
        at: usize,
        rendered: &[bool; MAX_VOICES],
    ) -> Option<usize> {
        let (id, leaving_key, leaving_pos) = self.voices[slot]
            .as_ref()
            .and_then(|v| Some((v.id?, v.graph.key, v.playhead)))?;
        self.resume_positions.save(leaving_key, leaving_pos);
        let (target, installed) = match (entering, voice) {
            (Some(entering), _) => {
                if let Some(v) = self.voices[slot].as_mut() {
                    v.id = None;
                }
                (Some(entering), None)
            }
            (None, Some(mut voice)) => {
                // Copy while `slot` still carries `MAIN_VOICE` so `copy_params` sees it.
                self.copy_params(&mut voice);
                if let Some(v) = self.voices[slot].as_mut() {
                    v.id = None;
                }
                // With every slot taken, the leaving cue gives up its tail for it.
                let free = self.free_slot().or_else(|| {
                    self.remove_voice(slot);
                    Some(slot)
                });
                if let Some(free) = free {
                    self.install(free, voice);
                }
                (free, free)
            }
            (None, None) => {
                if let Some(v) = self.voices[slot].as_mut() {
                    v.id = None;
                }
                (None, None)
            }
        };
        let target = target?;
        if let Some(voice) = self.voices[target].as_mut() {
            if voice.role == Role::Entering && !rendered[target] {
                voice.takes_over = Some((id, at));
            } else {
                voice.id = Some(id);
                voice.role = Role::Cue;
            }
            let cue = voice.graph.key;
            report(
                &mut self.events,
                EngineEvent::CueChanged {
                    voice: id,
                    cue,
                    position,
                    seq,
                },
            );
        }
        installed
    }

    /// Scale the voices (all of the mix so far) by the transport fade, moving it a step per
    /// frame towards 0 if a command waits for the music to fade out, else towards 1.
    fn apply_fade(&mut self, frames: usize) {
        let target = if self.after_fade.is_some() { 0.0 } else { 1.0 };
        if self.fade_gain == target && target == 1.0 {
            return;
        }
        let step = 1.0 / self.fade_frames.max(1) as f32;
        let mut gain = self.fade_gain;
        for frame in self.mix[..frames * 2].as_chunks_mut::<2>().0 {
            gain = if target > gain {
                (gain + step).min(target)
            } else {
                (gain - step).max(target)
            };
            frame[0] *= gain;
            frame[1] *= gain;
        }
        self.fade_gain = gain;
    }

    /// Scale the whole mix by the master gain, gliding it towards its target.
    fn apply_master(&mut self, frames: usize) {
        let mix = &mut self.mix[..frames * 2];
        let target = self.master_target;
        if self.master_gain == target {
            if target != 1.0 {
                mix.iter_mut().for_each(|s| *s *= target);
            }
            return;
        }
        let smoothing = gain_smoothing(self.sample_rate);
        let mut gain = self.master_gain;
        for frame in mix.as_chunks_mut::<2>().0 {
            gain += (target - gain) * smoothing;
            frame[0] *= gain;
            frame[1] *= gain;
        }
        // Land exactly on the target once inaudibly close (also keeps denormals away).
        self.master_gain = if (gain - target).abs() < 1e-5 {
            target
        } else {
            gain
        };
    }

    /// Add the preview's next `frames` to the mix; end it when its sound runs out.
    fn render_preview(&mut self, frames: usize) {
        let Some(voice) = &mut self.preview else {
            return;
        };
        let (left, right) = (voice.audio.output_channel(0), voice.audio.output_channel(1));
        let n = frames.min(left.len().saturating_sub(voice.position));
        let range = voice.position..voice.position + n;
        for ((out, l), r) in self.mix[..n * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(&left[range.clone()])
            .zip(&right[range])
        {
            out[0] += l;
            out[1] += r;
        }
        voice.position += n;
        if voice.position >= left.len() {
            self.end_preview();
        }
    }

    /// Bring a voice's gliding parameters to their values set (reported for the music).
    fn settle_params(&mut self, slot: usize) {
        if let Some(voice) = self.voices[slot].as_mut() {
            let is_music = voice.id == Some(MAIN_VOICE);
            let events = &mut self.events;
            voice.graph.settle_params(&mut |id, value, moving| {
                if is_music {
                    report_param(events, id, value, moving)
                }
            });
        }
    }

    /// Report the music's elements as idle: its playback state is being thrown away.
    fn forget_activity(&mut self, slot: usize) {
        if let Some(voice) = self.voices[slot]
            .as_mut()
            .filter(|v| v.id == Some(MAIN_VOICE))
        {
            let key = voice.graph.key;
            let events = &mut self.events;
            voice.graph.forget_activity(&mut |element, activity| {
                report_activity(events, key, element, activity)
            });
        }
    }

    /// Stop the preview, report it, and send its sound back to be freed off this thread.
    fn end_preview(&mut self) {
        if let Some(voice) = self.preview.take() {
            let _ = self.events.try_push(EngineEvent::PreviewEnded(voice.id));
            // The handle keeps fewer things in flight than this queue holds, so this push
            // cannot fail; if it somehow did, freeing here is a glitch, not a leak.
            let _ = self.garbage.try_push(Garbage::Preview(voice.audio));
        }
    }
}

/// Build an output stream whose callback renders with the engine received on `handoff`
/// (silence until it arrives).
fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    handoff: std::sync::mpsc::Receiver<AudioEngine>,
) -> Result<cpal::Stream, cpal::Error>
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

/// Tell the handle something happened. A full queue drops the report.
pub(crate) fn report(events: &mut HeapProd<EngineEvent>, event: EngineEvent) {
    let _ = events.try_push(event);
}

/// Tell the handle where a gliding parameter has got to. A full queue drops the report; the
/// next one corrects it.
pub(crate) fn report_param(events: &mut HeapProd<EngineEvent>, id: u32, value: f32, moving: bool) {
    let _ = events.try_push(EngineEvent::Param { id, value, moving });
}

/// Tell the handle an element's activity changed. A full queue drops the report: the editor
/// then shows the element's previous state until it next changes.
pub(crate) fn report_activity(
    events: &mut HeapProd<EngineEvent>,
    cue: (BankId, CueId),
    element: u64,
    activity: ElementActivity,
) {
    let _ = events.try_push(EngineEvent::Activity {
        cue,
        element,
        activity,
    });
}
