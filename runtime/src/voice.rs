//! One strand of playback on the audio thread: a cue's graph with its own playhead, fades and
//! waiting change of cue. The engine plays several at once (the music, beds, stingers, and
//! cues ringing out or coming in during a change of cue) and sums them.
//!
//! A voice renders until something needs the engine: a new voice to start (the entering cue
//! of a change, starting early for its pickup), the hand-over of a change of cue, the moment
//! for a waiting stinger, or its own end. The engine acts on it and the voice carries on from
//! there, so nothing here allocates.

use ringbuf::HeapProd;

use crate::element::CrossfadeCurve;
use crate::engine::{EngineEvent, report, report_activity, report_param};
use crate::graph::CueGraph;

/// Identifies a voice to the game: the music (the editor's transport) is [`MAIN_VOICE`];
/// beds and stingers get their own.
pub type VoiceId = u32;

/// The voice the transport plays and the editor shows.
pub const MAIN_VOICE: VoiceId = 0;

/// Most events at one position (jumps, loop wraps) handled before at least a frame plays, so
/// regions that keep jumping into each other cannot hang the audio thread.
const MAX_EVENTS_IN_PLACE: u32 = 8;

/// When a change of cue leaves the playing cue, worked out by the handle from its markers.
pub(crate) enum ExitPlan {
    Now,
    /// At the next of these positions (sorted) that the playhead reaches.
    At(Box<[u64]>),
    LoopEnd,
    CueEnd,
}

/// Where a change of cue enters the new cue.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EntryPlan {
    Position(u64),
    /// Where the cue being left had got to.
    SamePosition,
    /// Where the target cue itself last exited (0 if none remembered).
    ResumePosition,
}

/// A change of cue, as the audio thread carries it out.
pub(crate) struct Plan {
    /// Which change it is, numbered by the handle: the change's [`EngineEvent::CueChanged`]
    /// says so, telling it apart from earlier changes to the same cue.
    ///
    /// [`EngineEvent::CueChanged`]: crate::engine::EngineEvent::CueChanged
    pub(crate) seq: u64,
    /// The cue changed to; taken when it starts playing.
    pub(crate) graph: Option<Box<CueGraph>>,
    pub(crate) exit: ExitPlan,
    pub(crate) entry: EntryPlan,
    /// Frames of the new cue played before its entry, ahead of the exit point.
    pub(crate) pickup: u64,
    pub(crate) fade_in: u64,
    pub(crate) fade_in_curve: CrossfadeCurve,
    /// Frames the old cue fades out over (`None`: the session's fade time), ending `tail`
    /// frames after the exit point.
    pub(crate) fade_out: Option<u64>,
    pub(crate) fade_out_curve: CrossfadeCurve,
    pub(crate) tail: u64,
    /// The exit point when leaving at once, fixed at the first look.
    pub(crate) now: Option<u64>,
}

/// A stinger waiting for its moment in the music.
pub(crate) struct StingerPlan {
    pub(crate) voice: VoiceId,
    /// Its cue; taken when it starts playing.
    pub(crate) graph: Option<Box<CueGraph>>,
    /// The music's positions it may start at (empty: at once).
    pub(crate) points: Box<[u64]>,
    /// Frames within which a stinger of the same cue is refused.
    pub(crate) not_within: u64,
}

/// What a voice is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// Playing a cue (the music, or a bed).
    Cue,
    /// Coming in for a change of cue, ahead of the exit point (its pickup).
    Entering,
    /// Ringing out after a change of cue.
    Tail,
    /// A stinger: plays its cue once.
    Stinger,
    /// A sound effect triggered via `play_sfx`, decoupled from the music transport.
    Sfx,
}

/// A fade from silence, `elapsed` frames into `len`.
#[derive(Clone, Copy, Debug)]
struct FadeIn {
    elapsed: u64,
    len: u64,
    curve: CrossfadeCurve,
}

/// A fade to silence: full for `delay` more frames, then down over `total`, `left` to go.
#[derive(Clone, Copy, Debug)]
struct Release {
    delay: u64,
    left: u64,
    total: u64,
    curve: CrossfadeCurve,
}

impl Release {
    /// Silent `to_silence` frames from now, the last `fade` of them fading.
    fn new(to_silence: u64, fade: u64, curve: CrossfadeCurve) -> Self {
        let total = fade.min(to_silence);
        Self {
            delay: to_silence - total,
            left: total,
            total,
            curve,
        }
    }

    fn fading(&self) -> bool {
        self.delay == 0 && self.left < self.total
    }

    fn silent(&self) -> bool {
        self.delay == 0 && self.left == 0
    }
}

/// What stopped a voice's rendering partway through a block, for the engine to act on.
pub(crate) enum Step {
    /// The block is done.
    Done,
    /// Start this voice in the free slot the context offered, `at` frames into the block:
    /// a change of cue's entering cue, coming in early for its pickup.
    Spawn { at: usize, voice: Voice },
    /// The change of cue reached its exit point `at` frames into the block: the entering
    /// voice (in slot `entering`, or `voice` to start now) takes over this voice's ID, and
    /// this one rings out. The plan's shell goes back to be freed.
    Handover {
        at: usize,
        /// Where the new cue is at the exit point: its entry.
        position: u64,
        entering: Option<usize>,
        voice: Option<Voice>,
        plan: Box<Plan>,
    },
    /// The music reached the waiting stinger's moment, `at` frames into the block.
    Stinger { at: usize },
    /// The playhead is about to jump, `at` frames into the block, while the entering cue
    /// plays its pickup: take that back (its graph to the plan) for it to start again in
    /// step with the playhead where it lands.
    Recall { at: usize },
    /// The voice has finished.
    Ended,
}

/// What a voice needs from the engine to render.
pub(crate) struct VoiceCtx<'a> {
    pub(crate) events: &'a mut HeapProd<EngineEvent>,
    pub(crate) bus: &'a mut [f32],
    pub(crate) sample_rate: u32,
    /// The session's fade time, in frames.
    pub(crate) fade_frames: u64,
    /// Whether this is the music (it reports element activity).
    pub(crate) is_main: bool,
    /// A free slot for an entering voice, if there is one.
    pub(crate) free_slot: Option<usize>,
    /// The music's moments for a waiting stinger (main voice only).
    pub(crate) stinger_points: Option<&'a [u64]>,
    /// Saved resume playhead for the voice's pending target cue (0 if none remembered).
    pub(crate) resume_position: u64,
}

pub(crate) struct Voice {
    /// `None` while entering or ringing out.
    pub(crate) id: Option<VoiceId>,
    pub(crate) role: Role,
    /// Mixer bus slot index (`0..MAX_BUSES`) this voice routes to.
    pub(crate) bus: u8,
    pub(crate) graph: Box<CueGraph>,
    pub(crate) playhead: u64,
    pub(crate) playing: bool,
    /// Paused by the transport (resumed with it).
    pub(crate) paused: bool,
    /// Where a jump last landed the playhead, so it does not jump again before moving on.
    landed: Option<u64>,
    fade_in: Option<FadeIn>,
    release: Option<Release>,
    /// A change of cue waiting for this voice's exit point.
    pub(crate) pending: Option<Box<Plan>>,
    /// The slot of the voice coming in for the pending change, once it has started.
    pub(crate) entering: Option<usize>,
    /// Frames of the current block before this voice starts (started partway through it).
    pub(crate) delay: usize,
    /// An entering voice whose exit point the leaving voice reached in this block: it takes
    /// over this ID that many frames in, playing its pickup up to there as before.
    pub(crate) takes_over: Option<(VoiceId, usize)>,
    /// Playback speed ratio (`1.0` = native rate; `!= 1.0` uses fractional interpolation).
    pub(crate) pitch_ratio: f64,
    /// Sub-sample playhead fraction in `[0.0, 1.0)` when `pitch_ratio != 1.0`.
    playhead_frac: f64,
    /// Per-voice linear gain scale (rolled scatter * trigger gain; `1.0` for music/beds).
    pub(crate) gain_scale: f32,
    /// Per-voice stereo balance pan offset in `-1.0..=1.0` (`0.0` = center).
    pub(crate) pan_offset: f32,
    /// Optional looping override (`Some(true)` forces looping, `Some(false)` forces one-shot).
    pub(crate) looping_override: Option<bool>,
    /// Audio-thread clock frame when this voice started (used by `VoiceSteal::Oldest`).
    pub(crate) started_at: u64,
}

impl Voice {
    /// A voice playing `graph` from `position`, fading in over `fade_in` frames.
    pub(crate) fn new(
        id: Option<VoiceId>,
        role: Role,
        mut graph: Box<CueGraph>,
        position: u64,
        fade_in: u64,
        curve: CrossfadeCurve,
    ) -> Self {
        graph.reset();
        let bus = graph.bus;
        Self {
            id,
            role,
            bus,
            graph,
            playhead: position,
            playing: true,
            paused: false,
            landed: Some(position),
            fade_in: (fade_in > 0).then_some(FadeIn {
                elapsed: 0,
                len: fade_in,
                curve,
            }),
            release: None,
            pending: None,
            entering: None,
            delay: 0,
            takes_over: None,
            pitch_ratio: 1.0,
            playhead_frac: 0.0,
            gain_scale: 1.0,
            pan_offset: 0.0,
            looping_override: None,
            started_at: 0,
        }
    }

    /// Fade in from silence over `frames` from here (none if 0), as on resuming partway
    /// through after a pause faded it out.
    pub(crate) fn fade_in_from_here(&mut self, frames: u64) {
        self.fade_in = (frames > 0).then_some(FadeIn {
            elapsed: 0,
            len: frames,
            curve: CrossfadeCurve::Linear,
        });
    }

    /// Fade out to silence over `frames` (at once if 0), then end.
    pub(crate) fn release(&mut self, frames: u64, curve: CrossfadeCurve) {
        self.release = Some(Release::new(frames, frames, curve));
    }

    /// Give up the pending change of cue, and the fade out it had begun: the plan to be
    /// freed, and the slot of the voice that had come in early for it (to be stopped).
    pub(crate) fn cancel_pending(&mut self) -> (Option<Box<Plan>>, Option<usize>) {
        let plan = self.pending.take();
        if plan.is_some() {
            self.release = None;
        }
        (plan, self.entering.take())
    }

    /// Whether it has faded out completely and has nothing left to do.
    pub(crate) fn finished(&self) -> bool {
        self.release.is_some_and(|r| r.silent()) && self.pending.is_none()
    }

    /// The playhead jumps to `to` (a seek, a jump, the loop wrapping). A change of cue due at
    /// once stays as far away as it was.
    pub(crate) fn jumped(&mut self, to: u64) {
        if let Some(pending) = &mut self.pending
            && let Some(now) = &mut pending.now
        {
            *now = to + now.saturating_sub(self.playhead);
        }
        self.playhead = to;
        self.playhead_frac = 0.0;
        self.landed = None;
    }

    fn fade_out_frames(plan: &Plan, ctx: &VoiceCtx) -> u64 {
        plan.fade_out.unwrap_or(ctx.fade_frames)
    }

    /// The pending change's exit point, with the playhead at `playhead`; `None` while it
    /// waits for the loop to come round.
    fn exit_point(&self, plan: &Plan, now: u64) -> Option<u64> {
        exit_point(&plan.exit, &self.graph, self.playhead, now)
    }

    /// Render the rest of this block, from `from` frames in, into `out` (this voice's
    /// scratch, `frames` long), until the block ends or something needs the engine.
    pub(crate) fn render(
        &mut self,
        ctx: &mut VoiceCtx,
        out: &mut [f32],
        from: usize,
        frames: usize,
    ) -> Step {
        let key = self.graph.key;
        let mut done = from.max(self.delay);
        let mut in_place = 0;
        loop {
            if in_place < MAX_EVENTS_IN_PLACE {
                match self.act_at_playhead(ctx, done) {
                    Act::Nothing => {}
                    Act::Moved => {
                        in_place += 1;
                        continue;
                    }
                    Act::Step(step) => return step,
                }
            }
            if done >= frames {
                return Step::Done;
            }
            // Render up to whatever happens next.
            let start = self.playhead;
            let pitched = (self.pitch_ratio - 1.0).abs() > 1e-6;
            let (n, stop, end_frac) = if !pitched {
                let mut stop = start + (frames - done) as u64;
                if let Some((_, end)) = self.loop_range()
                    && start < end
                {
                    stop = stop.min(end);
                }
                if let Some(plan) = &self.pending {
                    let now = plan.now.unwrap_or(start);
                    if let Some(point) = self.exit_point(plan, now).filter(|&p| p > start) {
                        stop = stop.min(point);
                        // The entering cue starts early by its pickup.
                        let pickup_at = point.saturating_sub(plan.pickup);
                        if self.entering.is_none() && plan.pickup > 0 && pickup_at > start {
                            stop = stop.min(pickup_at);
                        }
                        // The fade out ends `tail` frames after the exit point.
                        if !self.release.is_some_and(|r| r.fading()) {
                            let fade = Self::fade_out_frames(plan, ctx);
                            self.release = Some(Release::new(
                                point - start + plan.tail,
                                fade,
                                plan.fade_out_curve,
                            ));
                        }
                    }
                }
                if let Some(jump) = self.graph.next_jump(start) {
                    stop = stop.min(jump.at);
                }
                if let Some(points) = ctx.stinger_points
                    && let Some(point) = next_point(points, &self.graph, start)
                {
                    stop = stop.min(point);
                }
                let n = (stop - start) as usize;
                let chunk = &mut out[done * 2..(done + n) * 2];
                let events = &mut *ctx.events;
                let is_main = ctx.is_main;
                self.graph.render(
                    start,
                    chunk,
                    ctx.bus,
                    ctx.sample_rate,
                    &mut |element, activity| {
                        if is_main {
                            report_activity(events, key, element, activity)
                        }
                    },
                );
                self.apply_envelope(chunk);
                (n, stop, 0.0)
            } else {
                let start_pos = start as f64 + self.playhead_frac;
                let max_out = frames - done;
                let full_end = start_pos + max_out as f64 * self.pitch_ratio;
                let mut stop_limit = full_end.ceil() as u64;
                if let Some((_, end)) = self.loop_range()
                    && start < end
                {
                    stop_limit = stop_limit.min(end);
                }
                if let Some(jump) = self.graph.next_jump(start) {
                    stop_limit = stop_limit.min(jump.at);
                }
                if self.loop_range().is_none()
                    && self.role == Role::Sfx
                    && start < self.graph.cue_end
                {
                    stop_limit = stop_limit.min(self.graph.cue_end);
                }
                let n = if (stop_limit as f64) < full_end {
                    let rem = (stop_limit as f64 - start_pos).max(0.0);
                    ((rem / self.pitch_ratio).ceil() as usize).clamp(1, max_out)
                } else {
                    max_out
                };
                let chunk = &mut out[done * 2..(done + n) * 2];
                let events = &mut *ctx.events;
                let is_main = ctx.is_main;
                self.graph.render_pitched(
                    start_pos,
                    self.pitch_ratio,
                    chunk,
                    ctx.bus,
                    ctx.sample_rate,
                    &mut |element, activity| {
                        if is_main {
                            report_activity(events, key, element, activity)
                        }
                    },
                );
                self.apply_envelope(chunk);
                let end_pos = start_pos + n as f64 * self.pitch_ratio;
                let stop = end_pos.floor() as u64;
                (n, stop, end_pos - stop as f64)
            };
            if let Some(id) = self.id {
                for &(position, marker) in self.graph.markers_in(start, stop) {
                    report(
                        ctx.events,
                        EngineEvent::Marker {
                            voice: id,
                            cue: key,
                            id: marker,
                            position,
                        },
                    );
                }
                // Beats of the music and beds (stingers and SFX keep quiet).
                if self.role == Role::Cue {
                    for &(position, bar, beat) in self.graph.beats_in(start, stop) {
                        report(
                            ctx.events,
                            EngineEvent::Beat {
                                voice: id,
                                cue: key,
                                bar,
                                beat,
                                position,
                            },
                        );
                    }
                }
                if start < self.graph.cue_end && self.graph.cue_end <= stop {
                    report(
                        ctx.events,
                        EngineEvent::CueEnded {
                            voice: id,
                            cue: key,
                        },
                    );
                }
            }
            self.playhead = stop;
            self.playhead_frac = end_frac;
            done += n;
            in_place = 0;
            if self.finished() || self.past_its_end() {
                return Step::Ended;
            }
        }
    }

    /// The part of its cue the voice loops. A stinger plays its cue once, through to the end
    /// even if the cue loops.
    /// Whether the playhead, at `playhead`, jumps (a jump region, the loop wrapping) rather
    /// than playing on.
    fn jumps_at(&self, playhead: u64) -> bool {
        (self.landed != Some(playhead) && self.graph.jump_at(playhead).is_some())
            || self.loop_range().is_some_and(|(_, end)| playhead >= end)
    }

    fn loop_range(&self) -> Option<(u64, u64)> {
        match self.role {
            Role::Stinger => None,
            Role::Sfx => match self.looping_override {
                Some(false) => None,
                Some(true) => self
                    .graph
                    .loop_range
                    .or_else(|| (self.graph.cue_end > 0).then_some((0, self.graph.cue_end))),
                None => self.graph.loop_range,
            },
            Role::Cue | Role::Entering | Role::Tail => self.graph.loop_range,
        }
    }

    /// Whether a voice that plays its cue once (anything but the music and a cue ringing
    /// out) has passed the end of it.
    fn past_its_end(&self) -> bool {
        let plays_once = match self.role {
            Role::Stinger => true,
            Role::Sfx => self.loop_range().is_none(),
            Role::Cue => self.id != Some(MAIN_VOICE) && self.graph.loop_range.is_none(),
            Role::Entering | Role::Tail => false,
        };
        plays_once && self.pending.is_none() && self.playhead >= self.graph.cue_end
    }

    /// Scale a rendered chunk by the voice's fades, gain scale, and pan offset.
    fn apply_envelope(&mut self, chunk: &mut [f32]) {
        let has_gain_pan = (self.gain_scale - 1.0).abs() > 1e-6 || self.pan_offset.abs() > 1e-6;
        if self.fade_in.is_none() && self.release.is_none() && !has_gain_pan {
            return;
        }
        let pan = self.pan_offset.clamp(-1.0, 1.0);
        let pan_l = (if pan <= 0.0 { 1.0 } else { 1.0 - pan }) * self.gain_scale;
        let pan_r = (if pan >= 0.0 { 1.0 } else { 1.0 + pan }) * self.gain_scale;
        if self.fade_in.is_none() && self.release.is_none() {
            for frame in chunk.as_chunks_mut::<2>().0 {
                frame[0] *= pan_l;
                frame[1] *= pan_r;
            }
            return;
        }
        for frame in chunk.as_chunks_mut::<2>().0 {
            let mut gain = 1.0;
            if let Some(fade) = &mut self.fade_in {
                fade.elapsed += 1;
                gain *= fade.curve.gain(fade.elapsed as f32 / fade.len as f32);
                if fade.elapsed >= fade.len {
                    self.fade_in = None;
                }
            }
            if let Some(release) = &mut self.release {
                if release.delay > 0 {
                    release.delay -= 1;
                } else {
                    release.left = release.left.saturating_sub(1);
                    gain *= if release.total == 0 {
                        0.0
                    } else {
                        release
                            .curve
                            .gain(release.left as f32 / release.total as f32)
                    };
                }
            }
            frame[0] *= gain * pan_l;
            frame[1] *= gain * pan_r;
        }
    }

    /// Act on what happens with the playhead exactly where it is, in order of precedence: the
    /// entering cue starting (its pickup), the change of cue at its exit point, a jump, the
    /// loop wrapping, a waiting stinger's moment.
    fn act_at_playhead(&mut self, ctx: &mut VoiceCtx, done: usize) -> Act {
        let (playhead, key) = (self.playhead, self.graph.key);
        if let Some(mut plan) = self.pending.take() {
            let fade = Self::fade_out_frames(&plan, ctx);
            let now = *plan
                .now
                .get_or_insert(playhead + fade.saturating_sub(plan.tail));
            let point = self.exit_point(&plan, now);
            // The pickup: the entering cue starts ahead of the exit point (later than planned
            // if asked for late, so shorter). Not where the playhead jumps away (it would be
            // taken back at once): it starts once the playhead comes near again.
            if let Some(point) = point
                && self.entering.is_none()
                && !self.jumps_at(playhead)
                && plan.pickup > 0
                && point > playhead
                && point - playhead <= plan.pickup
                && let Some(slot) = ctx.free_slot
                && let Some(graph) = plan.graph.take()
            {
                let early = point - playhead;
                let entry = entry_position(plan.entry, point, ctx.resume_position);
                let mut voice = Voice::new(
                    None,
                    Role::Entering,
                    graph,
                    entry.saturating_sub(early),
                    plan.fade_in,
                    plan.fade_in_curve,
                );
                voice.delay = done;
                self.entering = Some(slot);
                self.pending = Some(plan);
                return Act::Step(Step::Spawn { at: done, voice });
            }
            if point.is_some_and(|p| p <= playhead) {
                self.report_markers_at(ctx, playhead);
                if ctx.is_main {
                    let events = &mut *ctx.events;
                    self.graph.forget_activity(&mut |element, activity| {
                        report_activity(events, key, element, activity)
                    });
                }
                // Ring out for the tail, fading to silence at its end.
                if !self.release.is_some_and(|r| r.fading()) {
                    self.release = Some(Release::new(plan.tail, fade, plan.fade_out_curve));
                }
                let entering = self.entering.take();
                let voice = match (entering, plan.graph.take()) {
                    (Some(_), graph) => {
                        // It came in early; the plan keeps nothing more to start.
                        plan.graph = graph;
                        None
                    }
                    (None, Some(graph)) => {
                        let entry = entry_position(plan.entry, playhead, ctx.resume_position);
                        let mut voice = Voice::new(
                            None,
                            Role::Cue,
                            graph,
                            entry,
                            plan.fade_in,
                            plan.fade_in_curve,
                        );
                        voice.delay = done;
                        Some(voice)
                    }
                    (None, None) => None,
                };
                self.role = Role::Tail;
                return Act::Step(Step::Handover {
                    at: done,
                    position: entry_position(plan.entry, playhead, ctx.resume_position),
                    entering,
                    voice,
                    plan,
                });
            }
            self.pending = Some(plan);
        }
        if self.landed != Some(playhead)
            && let Some(jump) = self.graph.jump_at(playhead)
        {
            if self.entering.is_some() {
                return Act::Step(Step::Recall { at: done });
            }
            self.report_markers_at(ctx, playhead);
            self.jumped(jump.to);
            self.landed = Some(jump.to);
            self.graph.wrap();
            if let Some(id) = self.id {
                report(
                    ctx.events,
                    EngineEvent::Jumped {
                        voice: id,
                        cue: key,
                        id: jump.id,
                        from: playhead,
                        to: jump.to,
                    },
                );
            }
            return Act::Moved;
        }
        if let Some((start, end)) = self.loop_range()
            && playhead >= end
        {
            if self.entering.is_some() {
                return Act::Step(Step::Recall { at: done });
            }
            if (self.pitch_ratio - 1.0).abs() > 1e-6 {
                let overshoot = (self.playhead as f64 + self.playhead_frac - end as f64).max(0.0);
                let loop_len = (end - start).max(1) as f64;
                let wrapped = start as f64 + (overshoot % loop_len);
                let int_pos = wrapped.floor() as u64;
                self.jumped(int_pos);
                self.playhead_frac = wrapped - int_pos as f64;
            } else {
                self.jumped(start);
            }
            self.graph.wrap();
            if let Some(id) = self.id {
                report(
                    ctx.events,
                    EngineEvent::Looped {
                        voice: id,
                        cue: key,
                        from: end,
                        to: start,
                    },
                );
            }
            return Act::Moved;
        }
        if let Some(points) = ctx.stinger_points
            && points.contains(&playhead)
        {
            ctx.stinger_points = None;
            return Act::Step(Step::Stinger { at: done });
        }
        Act::Nothing
    }

    /// Report the markers exactly at `position`, which the playhead reached but leaves at once.
    fn report_markers_at(&self, ctx: &mut VoiceCtx, position: u64) {
        let Some(id) = self.id else {
            return;
        };
        for &(position, marker) in self.graph.markers_in(position, position + 1) {
            report(
                ctx.events,
                EngineEvent::Marker {
                    voice: id,
                    cue: self.graph.key,
                    id: marker,
                    position,
                },
            );
        }
    }

    /// Glide its parameters for a block; only the music reports where they have got to.
    pub(crate) fn glide(&mut self, frames: usize, ctx: &mut VoiceCtx) {
        let events = &mut *ctx.events;
        let is_main = ctx.is_main;
        self.graph
            .glide(frames, ctx.sample_rate, &mut |id, value, moving| {
                if is_main {
                    report_param(events, id, value, moving)
                }
            });
    }
}

/// What acting at the playhead did.
// Returned by value on the audio thread; boxing would allocate on the real-time path.
#[allow(clippy::large_enum_variant)]
enum Act {
    Nothing,
    /// The playhead moved (a jump, the loop): look again.
    Moved,
    Step(Step),
}

/// Where a change of cue enters the new cue, the old one leaving at `left_at` and the new
/// cue's remembered exit playhead at `resume_position`.
fn entry_position(entry: EntryPlan, left_at: u64, resume_position: u64) -> u64 {
    match entry {
        EntryPlan::Position(position) => position,
        EntryPlan::SamePosition => left_at,
        EntryPlan::ResumePosition => resume_position,
    }
}

/// The next of `points` (sorted) the playhead reaches from `playhead` in `graph`: strictly
/// after it, before the loop wraps. `None` if none comes before the loop comes round (or at
/// all).
pub(crate) fn next_point(points: &[u64], graph: &CueGraph, playhead: u64) -> Option<u64> {
    let limit = graph.loop_range.map_or(u64::MAX, |r| r.1);
    points
        .iter()
        .find(|&&p| p > playhead && p <= limit)
        .copied()
}

/// Whether the playhead, at `playhead` in `graph`, will reach one of `points` (sorted): one
/// lies ahead before the loop wraps, or the loop comes round to one.
pub(crate) fn reaches(points: &[u64], graph: &CueGraph, playhead: u64) -> bool {
    next_point(points, graph, playhead).is_some()
        || graph.loop_range.is_some_and(|(start, end)| {
            playhead <= end && points.iter().any(|&p| p >= start && p <= end)
        })
}

/// Where a change of cue by `exit` leaves `graph`, with the playhead at `playhead`: the exit
/// point, `now` (the position to leave at if it is to leave at once), or `None` while it
/// waits for the loop to come round to an exit point.
pub(crate) fn exit_point(
    exit: &ExitPlan,
    graph: &CueGraph,
    playhead: u64,
    now: u64,
) -> Option<u64> {
    let reached = |point: u64| if point >= playhead { point } else { now };
    match exit {
        ExitPlan::Now => Some(now),
        ExitPlan::At(points) => {
            // A point the playhead is on counts as reached: looking only past it would pass
            // over it to the next one.
            let limit = graph.loop_range.map_or(u64::MAX, |r| r.1);
            if let Some(&point) = points.iter().find(|&&p| p >= playhead && p <= limit) {
                return Some(point);
            }
            // Inside a loop holding an exit point, the playhead comes round to it.
            let in_loop = graph.loop_range.is_some_and(|(start, end)| {
                playhead <= end && points.iter().any(|&p| p >= start && p <= end)
            });
            if in_loop { None } else { Some(now) }
        }
        ExitPlan::LoopEnd => Some(reached(graph.loop_range.map_or(graph.cue_end, |r| r.1))),
        ExitPlan::CueEnd => Some(reached(match graph.loop_range {
            Some((_, end)) if end < graph.cue_end => end,
            _ => graph.cue_end,
        })),
    }
}
