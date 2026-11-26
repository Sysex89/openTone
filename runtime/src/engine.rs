//! The audio thread.
//!
//! [`AudioEngine`] plays a [`CueGraph`] built by the engine handle and does nothing else: no
//! allocation, no freeing, no locks, no IO. Everything it needs arrives ready-made through
//! lock-free queues, and anything it is finished with goes back the same way to be freed on
//! the handle's side. `tests/realtime.rs` checks this with a counting allocator.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use ringbuf::traits::{Consumer, Producer};
use ringbuf::{HeapCons, HeapProd};

use std::sync::Arc;

use crate::assets::AudioData;
use crate::graph::{CueGraph, ElementActivity, gain_smoothing};
use crate::{BankId, CueId};

/// Frames rendered per internal step. Larger device buffers are rendered in several steps,
/// so the mix buffers never need to grow.
pub const MAX_BLOCK_FRAMES: usize = 4096;

/// Block size used to pace the engine when no audio device is available.
const NULL_OUTPUT_BLOCK_FRAMES: usize = 512;

/// Commands from the handle to the audio thread.
pub(crate) enum Command {
    /// Play this graph. With `reset`, or when it is a different cue from the current one,
    /// the transport stops and rewinds; otherwise playback continues where it was.
    SetGraph {
        graph: Box<CueGraph>,
        reset: bool,
    },
    /// Change to this graph's cue when the playing cue reaches its exit point (at once if
    /// nothing plays), entering it at `entry`.
    Transition {
        graph: Box<CueGraph>,
        entry: EntryPlan,
    },
    /// No cue is active.
    ClearGraph,
    Play,
    Pause,
    /// Pause and rewind to the start.
    Stop,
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
    },
}

/// Where a change of cue enters the new cue.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EntryPlan {
    Position(u64),
    /// Where the cue being left had got to.
    SamePosition,
}

/// A change of cue waiting for the playing cue's exit point.
struct Pending {
    graph: Box<CueGraph>,
    entry: EntryPlan,
    /// Where it leaves if it is to leave at once: a fade time after it was asked for (or the
    /// equivalent after the playhead jumps). Set at the first look.
    now: Option<u64>,
    /// Gain of the cue being left, falling to 0 at the exit point.
    gain: f32,
}

/// Most events at one position (jumps, loop wraps) handled before at least a frame plays, so
/// regions that keep jumping into each other cannot hang the audio thread.
const MAX_EVENTS_IN_PLACE: u32 = 8;

/// What the audio thread is done with, sent back to be freed by the handle.
pub(crate) enum Garbage {
    Graph(#[allow(dead_code)] Box<CueGraph>),
    Preview(Arc<AudioData>),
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
    /// The playhead reached a marker.
    Marker {
        cue: (BankId, CueId),
        id: u64,
        position: u64,
    },
    /// The loop wrapped from its end to its start.
    Looped {
        cue: (BankId, CueId),
        from: u64,
        to: u64,
    },
    /// A jump region jumped.
    Jumped {
        cue: (BankId, CueId),
        id: u64,
        from: u64,
        to: u64,
    },
    /// The playhead passed the end of the cue's last element.
    CueEnded {
        cue: (BankId, CueId),
    },
    /// A change of cue happened: this cue plays now.
    CueChanged {
        cue: (BankId, CueId),
        position: u64,
    },
}

/// The engine as it runs on the audio thread.
pub struct AudioEngine {
    commands: HeapCons<Command>,
    events: HeapProd<EngineEvent>,
    garbage: HeapProd<Garbage>,
    graph: Option<Box<CueGraph>>,
    preview: Option<PreviewVoice>,
    playing: bool,
    playhead: u64,
    sample_rate: u32,
    /// Number of interleaved channels in the device buffer.
    output_channels: usize,
    /// Stereo interleaved mix, `MAX_BLOCK_FRAMES` long.
    mix: Box<[f32]>,
    /// Per-layer scratch, same size as `mix`.
    bus: Box<[f32]>,
    /// Gain of the whole output: where it is heading, and where it is now (smoothed).
    master_target: f32,
    master_gain: f32,
    /// Length of the transport fade, in frames (0: none).
    fade_frames: u32,
    /// Gain of the cue: 1 while it plays, rising from 0 after it resumes partway through,
    /// falling to 0 while a command waits in `after_fade`.
    fade_gain: f32,
    /// A command that would cut the cue off (Stop, Pause, ClearGraph, or a graph that
    /// restarts the transport), held while the cue fades out. Later commands wait behind it.
    after_fade: Option<Command>,
    /// A change of cue waiting for the playing cue's exit point.
    pending: Option<Pending>,
    /// Where a jump last landed the playhead, so it does not jump again before moving on.
    landed: Option<u64>,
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
            graph: None,
            preview: None,
            playing: false,
            playhead: 0,
            sample_rate,
            output_channels: output_channels.max(1),
            mix: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            bus: vec![0.0; MAX_BLOCK_FRAMES * 2].into(),
            master_target: 1.0,
            master_gain: 1.0,
            fade_frames: 0,
            fade_gain: 1.0,
            after_fade: None,
            pending: None,
            landed: None,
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
            let _ = self.events.try_push(EngineEvent::Playhead(self.playhead));
        }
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

    /// Whether `command` would cut off a cue that is sounding, so must wait for it to fade.
    fn fades_out(&self, command: &Command) -> bool {
        let Some(current) = self
            .graph
            .as_ref()
            .filter(|_| self.playing && self.fade_frames > 0)
        else {
            return false;
        };
        match command {
            Command::Stop | Command::Pause | Command::ClearGraph => true,
            Command::SetGraph { graph, reset } => *reset || graph.key != current.key,
            _ => false,
        }
    }

    /// Carry out a command now. Returns whether the playhead moved.
    fn execute(&mut self, command: Command) -> bool {
        let mut moved = false;
        match command {
            Command::SetGraph { mut graph, reset } => {
                let same_cue = self.graph.as_ref().is_some_and(|g| g.key == graph.key);
                if !reset && !same_cue && self.graph.is_some() {
                    // An edit of the cue played before a change of cue, sent before the
                    // handle heard of the change: it no longer applies.
                    self.retire(graph);
                    return false;
                }
                if reset || !same_cue {
                    self.drop_pending();
                    self.forget_activity();
                    self.settle_params();
                    self.playing = false;
                    self.playhead = 0;
                    graph.reset();
                    moved = true;
                } else if let Some(old) = &self.graph {
                    graph.adopt_state(old);
                    if !self.playing {
                        graph.settle_gains();
                    }
                }
                if let Some(old) = self.graph.replace(graph) {
                    self.retire(old);
                }
            }
            Command::Transition { graph, entry } => {
                if self.playing && self.graph.is_some() {
                    // Wait for the exit point; a newer change replaces an older one.
                    self.drop_pending();
                    self.pending = Some(Pending {
                        graph,
                        entry,
                        now: None,
                        gain: 1.0,
                    });
                } else {
                    // Nothing playing: start the cue at its entry.
                    self.drop_pending();
                    let position = match entry {
                        EntryPlan::Position(position) => position,
                        EntryPlan::SamePosition => self.playhead,
                    };
                    self.switch_to(graph, position);
                    self.playing = true;
                    self.fade_gain = 1.0;
                    moved = true;
                }
            }
            Command::ClearGraph => {
                self.drop_pending();
                self.forget_activity();
                self.settle_params();
                self.playing = false;
                self.playhead = 0;
                moved = true;
                if let Some(old) = self.graph.take() {
                    self.retire(old);
                }
            }
            Command::Play => {
                if !self.playing {
                    // Mix and parameter changes made while stopped take effect at once, not
                    // as a fade or a glide.
                    if let Some(graph) = &mut self.graph {
                        graph.settle_gains();
                    }
                    self.settle_params();
                }
                if !self.playing {
                    // Resuming partway through fades in; starting from the top keeps the
                    // opening attack.
                    self.fade_gain = if self.fade_frames > 0 && self.playhead != 0 {
                        0.0
                    } else {
                        1.0
                    };
                }
                self.playing = true;
            }
            Command::Pause => self.playing = false,
            Command::Stop => {
                self.drop_pending();
                self.forget_activity();
                self.settle_params();
                self.playing = false;
                self.playhead = 0;
                if let Some(graph) = &mut self.graph {
                    graph.reset();
                }
                moved = true;
            }
            Command::Seek(position) => {
                self.jumped(position);
                if let Some(graph) = &mut self.graph {
                    let key = graph.key;
                    let events = &mut self.events;
                    graph.seek(position, &mut |element, activity| {
                        report_activity(events, key, element, activity)
                    });
                }
                moved = true;
            }
            Command::SetParam {
                id,
                value,
                immediate,
            } => {
                if let Some(graph) = &mut self.graph {
                    // Nothing glides while nothing plays.
                    let events = &mut self.events;
                    graph.set_param(
                        id,
                        value,
                        immediate || !self.playing,
                        &mut |id, value, moving| report_param(events, id, value, moving),
                    );
                }
            }
            Command::StartPreview { id, audio } => {
                self.end_preview();
                self.preview = Some(PreviewVoice {
                    id,
                    audio,
                    position: 0,
                });
            }
            Command::StopPreview => self.end_preview(),
            Command::SetOutput {
                master_volume,
                fade_ms,
            } => {
                self.master_target = master_volume.max(0.0);
                self.fade_frames = (fade_ms as u64 * self.sample_rate as u64 / 1000) as u32;
            }
            Command::NextPass => {
                if let Some(graph) = &mut self.graph {
                    let key = graph.key;
                    let events = &mut self.events;
                    graph.next_pass(self.playhead, &mut |element, activity| {
                        report_activity(events, key, element, activity)
                    });
                }
            }
        }
        moved
    }

    /// Hand a graph back to the handle to be freed off the audio thread.
    fn retire(&mut self, graph: Box<CueGraph>) {
        // The handle never has more things in flight than this queue holds, so this push
        // cannot fail; if it somehow did, freeing here is a glitch, not a leak.
        let _ = self.garbage.try_push(Garbage::Graph(graph));
    }

    /// Render `frames` (at most `MAX_BLOCK_FRAMES`) into `self.mix`: the cue if the transport
    /// is playing, then any preview on top. Returns whether the playhead moved.
    fn render(&mut self, frames: usize) -> bool {
        self.mix[..frames * 2].fill(0.0);
        let mut moved = self.render_cue(frames);
        self.apply_fade(frames);
        self.render_preview(frames);
        self.apply_master(frames);
        if self.fade_gain == 0.0
            && let Some(command) = self.after_fade.take()
        {
            // Faded out: carry out what was waiting, then whatever queued up behind it.
            moved |= self.execute(command);
            moved |= self.handle_commands();
        }
        moved
    }

    /// Scale the cue (all of the mix so far) by the transport fade, moving it a step per
    /// frame towards 0 if a command waits for the cue to fade out, else towards 1.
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

    /// Give up a change of cue that is waiting, if any.
    fn drop_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.retire(pending.graph);
        }
    }

    /// Play `graph` from `position`, in place of the current cue.
    fn switch_to(&mut self, mut graph: Box<CueGraph>, position: u64) {
        self.forget_activity();
        self.settle_params();
        graph.reset();
        let cue = graph.key;
        if let Some(old) = self.graph.replace(graph) {
            self.retire(old);
        }
        self.playhead = position;
        self.landed = Some(position);
        report(&mut self.events, EngineEvent::CueChanged { cue, position });
    }

    /// The playhead jumps to `to` (a seek, a jump, the loop wrapping). A change of cue due at
    /// once stays as far away as it was.
    fn jumped(&mut self, to: u64) {
        if let Some(pending) = &mut self.pending
            && let Some(now) = &mut pending.now
        {
            *now = to + now.saturating_sub(self.playhead);
        }
        self.playhead = to;
        self.landed = None;
    }

    /// Act on what happens with the playhead exactly where it is: a change of cue reaching
    /// its exit point, a jump, the loop wrapping (in that order of precedence). Returns
    /// whether the playhead moved.
    fn act_at_playhead(&mut self) -> bool {
        let Some(graph) = &self.graph else {
            return false;
        };
        let (playhead, key) = (self.playhead, graph.key);
        if let Some(pending) = &mut self.pending {
            let now = *pending
                .now
                .get_or_insert(playhead + self.fade_frames as u64);
            if graph
                .exit_point(playhead, now)
                .is_some_and(|p| p <= playhead)
            {
                self.report_markers_at(playhead);
                let pending = self.pending.take().expect("pending");
                let position = match pending.entry {
                    EntryPlan::Position(position) => position,
                    EntryPlan::SamePosition => playhead,
                };
                self.switch_to(pending.graph, position);
                return true;
            }
        }
        if self.landed != Some(playhead)
            && let Some(jump) = graph.jump_at(playhead)
        {
            self.report_markers_at(playhead);
            self.jumped(jump.to);
            self.landed = Some(jump.to);
            if let Some(graph) = &mut self.graph {
                graph.wrap(jump.to);
            }
            let event = EngineEvent::Jumped {
                cue: key,
                id: jump.id,
                from: playhead,
                to: jump.to,
            };
            report(&mut self.events, event);
            return true;
        }
        if let Some((start, end)) = graph.loop_range
            && playhead >= end
        {
            self.jumped(start);
            if let Some(graph) = &mut self.graph {
                graph.wrap(start);
            }
            let event = EngineEvent::Looped {
                cue: key,
                from: end,
                to: start,
            };
            report(&mut self.events, event);
            return true;
        }
        false
    }

    /// Report the markers exactly at `position`, which the playhead reached but leaves at once.
    fn report_markers_at(&mut self, position: u64) {
        if let Some(graph) = &self.graph {
            for &(position, id) in graph.markers_in(position, position + 1) {
                let event = EngineEvent::Marker {
                    cue: graph.key,
                    id,
                    position,
                };
                report(&mut self.events, event);
            }
        }
    }

    /// Bring the current graph's gliding parameters to their values set, and report them.
    fn settle_params(&mut self) {
        if let Some(graph) = &mut self.graph {
            let events = &mut self.events;
            graph.settle_params(&mut |id, value, moving| report_param(events, id, value, moving));
        }
    }

    /// Report the current graph's elements as idle: its playback state is being thrown away.
    fn forget_activity(&mut self) {
        if let Some(graph) = &mut self.graph {
            let key = graph.key;
            let events = &mut self.events;
            graph.forget_activity(&mut |element, activity| {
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

    /// Render the cue into the (cleared) mix, advancing the playhead. The loop wraps, regions
    /// jump and a waiting change of cue happens on the exact frame, even mid-block. Returns
    /// whether the playhead moved.
    fn render_cue(&mut self, frames: usize) -> bool {
        let Some(graph) = self.graph.as_mut().filter(|_| self.playing) else {
            return false;
        };
        // Parameters move once a block, before anything reads them.
        let events = &mut self.events;
        graph.glide(frames, self.sample_rate, &mut |id, value, moving| {
            report_param(events, id, value, moving)
        });
        let mut done = 0;
        let mut in_place = 0;
        loop {
            if in_place < MAX_EVENTS_IN_PLACE && self.act_at_playhead() {
                in_place += 1;
                continue;
            }
            if done == frames {
                break;
            }
            let Some(graph) = self.graph.as_mut() else {
                break;
            };
            // Render up to whatever happens next.
            let start = self.playhead;
            let mut stop = start + (frames - done) as u64;
            if let Some((_, end)) = graph.loop_range
                && start < end
            {
                stop = stop.min(end);
            }
            let exit = self.pending.as_ref().and_then(|pending| {
                let now = pending.now.unwrap_or(start + self.fade_frames as u64);
                graph.exit_point(start, now).filter(|&p| p > start)
            });
            if let Some(point) = exit {
                stop = stop.min(point);
            }
            if let Some(jump) = graph.next_jump(start) {
                stop = stop.min(jump.at);
            }
            let n = (stop - start) as usize;
            let key = graph.key;
            let events = &mut self.events;
            let mix = &mut self.mix[done * 2..(done + n) * 2];
            graph.render(
                start,
                mix,
                &mut self.bus,
                self.sample_rate,
                &mut |element, activity| report_activity(events, key, element, activity),
            );
            // Fade out to silence at the exit point of a change of cue.
            if let (Some(point), Some(pending)) = (exit, &mut self.pending) {
                let fade = self.fade_frames as u64;
                for (i, frame) in mix.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let left = point - (start + i as u64);
                    if left <= fade {
                        pending.gain -= pending.gain / left as f32;
                    }
                    frame[0] *= pending.gain;
                    frame[1] *= pending.gain;
                }
            }
            for &(position, id) in graph.markers_in(start, stop) {
                report(
                    events,
                    EngineEvent::Marker {
                        cue: key,
                        id,
                        position,
                    },
                );
            }
            if start < graph.cue_end && graph.cue_end <= stop {
                report(events, EngineEvent::CueEnded { cue: key });
            }
            self.playhead = stop;
            done += n;
            in_place = 0;
        }
        true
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
fn report(events: &mut HeapProd<EngineEvent>, event: EngineEvent) {
    let _ = events.try_push(event);
}

/// Tell the handle where a gliding parameter has got to. A full queue drops the report; the
/// next one corrects it.
fn report_param(events: &mut HeapProd<EngineEvent>, id: u32, value: f32, moving: bool) {
    let _ = events.try_push(EngineEvent::Param { id, value, moving });
}

/// Tell the handle an element's activity changed. A full queue drops the report: the editor
/// then shows the element's previous state until it next changes.
fn report_activity(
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
