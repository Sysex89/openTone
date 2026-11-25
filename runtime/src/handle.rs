//! The control side of the engine: owns the editable session and feeds the audio thread.

use std::collections::{HashMap, VecDeque};

use ringbuf::{HeapConsumer, HeapProducer};

use crate::assets::{AssetLoader, LoadQueue};
use crate::element::{Clip, Element, ElementType};
use crate::engine::{Command, EngineEvent};
use crate::graph::CueGraph;
use crate::layer::Layer;
use crate::{Bank, BankId, Cue, CueId, LoadPriority, Session, SessionInfo};

/// Most graphs that may be queued for, held by, or waiting to come back from the audio
/// thread at once. The garbage queue holds this many, so the audio thread can always return
/// a graph without freeing it itself.
pub(crate) const MAX_GRAPHS_IN_FLIGHT: usize = 8;

/// Requests to the engine. Edits take effect immediately in the handle's session; the audio
/// thread picks them up at its next block without interrupting playback.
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
    /// Add a clip whose audio is already loaded (see [`AssetLoader::clip`]). The engine assigns
    /// its ID. To load from disk without blocking, use [`AudioEngineHandle::load_clip`].
    AddClip {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        clip: Clip,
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
    /// Copy an element, clips included.
    DuplicateElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    },
    CreateBank {
        name: String,
        load_priority: LoadPriority,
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
    /// Swap in a fully built session (e.g. a loaded project).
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

/// Events for the UI, read with [`AudioEngineHandle::poll_events`].
#[derive(Debug, Clone)]
pub enum UIEvent {
    UpdatePlayhead(u64),
    SessionUpdated(SessionInfo),
    BankLoaded(BankId),
    BankUnloaded(BankId),
    /// No audio output could be opened; the engine keeps running silently. Carries the reason.
    OutputUnavailable(String),
    /// A clip requested with [`AudioEngineHandle::load_clip`] could not be loaded.
    ClipLoadFailed {
        path: String,
        error: String,
    },
}

/// Where a background clip load should land.
struct PendingClip {
    bank_id: BankId,
    cue_id: CueId,
    element_id: u64,
    element_offset_samples: u64,
}

/// A handle to the audio engine: the UI edits through it and reads events from it.
///
/// The handle owns the editable [`Session`]. Each edit updates it, recompiles the active
/// cue into a render graph and hands that to the audio thread. Loading audio happens on
/// background threads ([`AudioEngineHandle::load_clip`]) or on whatever thread calls
/// [`AssetLoader::load`], never on the audio thread or (unless you ask) the UI thread.
pub struct AudioEngineHandle {
    commands: HeapProducer<Command>,
    events: HeapConsumer<EngineEvent>,
    garbage: HeapConsumer<Box<CueGraph>>,
    /// Commands not yet accepted by the audio thread, in order. Holds at most one graph.
    outbox: VecDeque<Command>,
    graphs_in_flight: usize,
    session: Session,
    active_cue: Option<(BankId, CueId)>,
    ui_events: VecDeque<UIEvent>,
    loads: LoadQueue,
    pending_clips: HashMap<u64, PendingClip>,
    next_load_id: u64,
    pub sample_rate: u32,
    is_playing: bool,
}

impl AudioEngineHandle {
    pub(crate) fn new(
        commands: HeapProducer<Command>,
        events: HeapConsumer<EngineEvent>,
        garbage: HeapConsumer<Box<CueGraph>>,
        sample_rate: u32,
    ) -> Self {
        let mut handle = Self {
            commands,
            events,
            garbage,
            outbox: VecDeque::new(),
            graphs_in_flight: 0,
            session: default_session("Default Session".to_string(), sample_rate),
            active_cue: Some((0, 0)),
            ui_events: VecDeque::new(),
            loads: LoadQueue::new(AssetLoader::new(sample_rate)),
            pending_clips: HashMap::new(),
            next_load_id: 0,
            sample_rate,
            is_playing: false,
        };
        // Publish the default session so the UI shows the default bank immediately.
        handle.publish(true);
        handle.session_updated();
        handle
    }

    /// Apply a request. Transport requests reach the audio thread at its next block; edits
    /// change the session now and queue a `SessionUpdated` event.
    pub fn send(&mut self, message: EngineMessage) {
        match message {
            EngineMessage::Play => {
                self.is_playing = true;
                self.outbox.push_back(Command::Play);
            }
            EngineMessage::Pause => {
                self.is_playing = false;
                self.outbox.push_back(Command::Pause);
            }
            EngineMessage::Stop => {
                self.is_playing = false;
                self.outbox.push_back(Command::Stop);
            }
            EngineMessage::Seek(position) => self.outbox.push_back(Command::Seek(position)),
            EngineMessage::SetLoopEnabled { enabled } => {
                if let Some(cue) = self.active_cue_mut() {
                    cue.loop_enabled = enabled;
                    self.publish(false);
                }
            }
            EngineMessage::SetLoopRange { start, end } => {
                if let Some(cue) = self.active_cue_mut() {
                    let min_len = (cue.sample_rate as u64 / 100).max(1); // 10 ms
                    cue.loop_start = start;
                    cue.loop_end = end.max(start.saturating_add(min_len));
                    self.publish(false);
                }
            }
            edit => {
                let reset = self.apply_edit(edit);
                self.publish(reset);
                self.session_updated();
            }
        }
        self.flush();
    }

    /// Whether the transport is playing, as last requested.
    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.is_playing = playing;
    }

    /// The session as edited so far.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The cue being played and edited, if any.
    pub fn active_cue(&self) -> Option<(BankId, CueId)> {
        self.active_cue
    }

    /// Loads audio at the engine rate, blocking the calling thread. Clone it to load on
    /// threads of your own (e.g. when building a whole session).
    pub fn loader(&self) -> AssetLoader {
        self.loads.loader().clone()
    }

    /// Load `path` on a background thread and add it as a clip to an element of the given cue
    /// when it is ready. Failure is reported with [`UIEvent::ClipLoadFailed`].
    pub fn load_clip(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        path: &str,
        element_offset_samples: u64,
    ) {
        let id = self.next_load_id;
        self.next_load_id += 1;
        self.pending_clips.insert(
            id,
            PendingClip {
                bank_id,
                cue_id,
                element_id,
                element_offset_samples,
            },
        );
        self.loads.submit(id, path.to_string());
    }

    /// Number of [`AudioEngineHandle::load_clip`] requests still loading.
    pub fn loads_in_progress(&self) -> usize {
        self.pending_clips.len()
    }

    /// Replace the engine's session with one built elsewhere (e.g. a loaded project).
    pub fn replace_session(&mut self, session: Session, active_cue: Option<(BankId, CueId)>) {
        self.send(EngineMessage::ReplaceSession {
            session: Box::new(session),
            active_cue,
        });
    }

    /// Collect what happened since the last call: playhead movement, session changes,
    /// finished loads. Also frees whatever the audio thread is done with, so call it
    /// regularly (e.g. once per UI frame).
    pub fn poll_events(&mut self) -> std::collections::vec_deque::Drain<'_, UIEvent> {
        let mut playhead = None;
        while let Some(event) = self.events.pop() {
            match event {
                EngineEvent::Playhead(p) => playhead = Some(p),
                EngineEvent::OutputUnavailable(reason) => {
                    self.ui_events.push_back(UIEvent::OutputUnavailable(reason))
                }
            }
        }
        if let Some(p) = playhead {
            self.ui_events.push_back(UIEvent::UpdatePlayhead(p));
        }
        self.finish_loads();
        self.flush();
        self.ui_events.drain(..)
    }

    /// Add clips whose background loads have finished.
    fn finish_loads(&mut self) {
        let mut added = false;
        while let Some(done) = self.loads.try_recv() {
            // Gone if the session was replaced meanwhile.
            let Some(target) = self.pending_clips.remove(&done.id) else {
                continue;
            };
            match done.result {
                Ok(data) => {
                    let mut clip = Clip::new(data, target.element_offset_samples);
                    added |=
                        self.add_clip(target.bank_id, target.cue_id, target.element_id, &mut clip);
                }
                Err(e) => self.ui_events.push_back(UIEvent::ClipLoadFailed {
                    path: done.path,
                    error: e.to_string(),
                }),
            }
        }
        if added {
            self.publish(false);
            self.session_updated();
        }
    }

    fn add_clip(
        &mut self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        clip: &mut Clip,
    ) -> bool {
        let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) else {
            return false;
        };
        clip.id = cue.next_clip_id();
        clip.element_id = element_id;
        match find_element_mut(cue, element_id) {
            Some(element) => {
                element.add_clip(clip.clone());
                true
            }
            None => false,
        }
    }

    /// Apply an edit to the session. Returns true if playback must restart from the top
    /// (a different session or cue).
    fn apply_edit(&mut self, message: EngineMessage) -> bool {
        match message {
            EngineMessage::AddLayerToCue { bank_id, cue_id } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let id = cue.next_layer_id();
                    let name = format!("Layer {}", cue.layers.len());
                    cue.layers.push(Layer::new(id, name));
                }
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
                if let Some(layer) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.get_layer_mut(layer_id))
                {
                    layer.volume = volume.max(0.0);
                    layer.pan = pan.clamp(-1.0, 1.0);
                    layer.mute = mute;
                    layer.solo = solo;
                }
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
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id)
                    && cue.get_layer(layer_id).is_some()
                {
                    let id = cue.next_element_id();
                    if let Some(layer) = cue.get_layer_mut(layer_id) {
                        layer.elements.push(Element::new(
                            id,
                            layer_id,
                            element_type,
                            name,
                            start_time_samples,
                            duration_samples,
                        ));
                    }
                }
            }
            EngineMessage::MoveElementInCue {
                bank_id,
                cue_id,
                element_id,
                new_layer_id,
                new_start_time_samples,
                new_duration_samples,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let target_exists = cue.get_layer(new_layer_id).is_some();
                    let found = cue.layers.iter_mut().find_map(|l| {
                        let pos = l.elements.iter().position(|e| e.id == element_id)?;
                        Some((l.id, l.elements.remove(pos)))
                    });
                    if let Some((old_layer_id, mut element)) = found {
                        let layer_id = if target_exists {
                            new_layer_id
                        } else {
                            old_layer_id
                        };
                        element.layer_id = layer_id;
                        element.start_time_samples = new_start_time_samples;
                        element.duration_samples = new_duration_samples;
                        if let Some(layer) = cue.get_layer_mut(layer_id) {
                            layer.elements.push(element);
                        }
                    }
                }
            }
            EngineMessage::SetElementTypeInCue {
                bank_id,
                cue_id,
                element_id,
                element_type,
            } => {
                if let Some(element) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| find_element_mut(c, element_id))
                {
                    element.element_type = element_type;
                }
            }
            EngineMessage::AddClip {
                bank_id,
                cue_id,
                element_id,
                mut clip,
            } => {
                self.add_clip(bank_id, cue_id, element_id, &mut clip);
            }
            EngineMessage::MoveClip {
                clip_id,
                new_element_offset_samples,
                new_element_id,
            } => {
                if let Some(cue) = self.active_cue_mut() {
                    let target_exists = find_element_mut(cue, new_element_id).is_some();
                    let removed = cue
                        .layers
                        .iter_mut()
                        .flat_map(|l| l.elements.iter_mut())
                        .find_map(|e| e.remove_clip(clip_id));
                    if let Some(mut clip) = removed {
                        // If the target vanished, put the clip back where it was.
                        let element_id = if target_exists {
                            clip.element_offset_samples = new_element_offset_samples;
                            new_element_id
                        } else {
                            clip.element_id
                        };
                        if let Some(element) = find_element_mut(cue, element_id) {
                            clip.element_id = element_id;
                            element.add_clip(clip);
                        }
                    }
                }
            }
            EngineMessage::DeleteClip(clip_id) => {
                if let Some(cue) = self.active_cue_mut() {
                    for element in cue.layers.iter_mut().flat_map(|l| l.elements.iter_mut()) {
                        element.remove_clip(clip_id);
                    }
                }
            }
            EngineMessage::DeleteElementInCue {
                bank_id,
                cue_id,
                element_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    for layer in &mut cue.layers {
                        layer.elements.retain(|e| e.id != element_id);
                    }
                }
            }
            EngineMessage::DuplicateElementInCue {
                bank_id,
                cue_id,
                element_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id)
                    && let Some(original) = cue
                        .layers
                        .iter()
                        .flat_map(|l| l.elements.iter())
                        .find(|e| e.id == element_id)
                        .cloned()
                {
                    let id = cue.next_element_id();
                    let copy = original
                        .duplicate(id, format!("{} Copy", original.name), || cue.next_clip_id());
                    if let Some(layer) = cue.get_layer_mut(original.layer_id) {
                        layer.elements.push(copy);
                    }
                }
            }
            EngineMessage::CreateBank {
                name,
                load_priority,
            } => {
                let id = self.session.allocate_bank_id();
                self.session.add_bank(Bank::new(id, name, load_priority));
            }
            EngineMessage::LoadBank(bank_id) => {
                if self.session.load_bank(bank_id).is_ok() {
                    self.ui_events.push_back(UIEvent::BankLoaded(bank_id));
                }
            }
            EngineMessage::UnloadBank(bank_id) => {
                if self.session.unload_bank(bank_id).is_ok() {
                    self.ui_events.push_back(UIEvent::BankUnloaded(bank_id));
                }
            }
            EngineMessage::DeleteBank(bank_id) => {
                if self.session.remove_bank(bank_id).is_ok()
                    && matches!(self.active_cue, Some((b, _)) if b == bank_id)
                {
                    self.active_cue = None;
                    self.is_playing = false;
                }
            }
            EngineMessage::RenameBank { bank_id, new_name } => {
                if let Some(bank) = self.session.get_bank_mut(bank_id) {
                    bank.name = new_name;
                }
            }
            EngineMessage::CreateCue { bank_id, name } => {
                let sample_rate = self.sample_rate;
                if let Some(bank) = self.session.get_bank_mut(bank_id) {
                    let id = bank.allocate_cue_id();
                    bank.add_cue(Cue::new(id, name, sample_rate));
                }
            }
            EngineMessage::SelectCue { bank_id, cue_id } => {
                if self.active_cue != Some((bank_id, cue_id)) {
                    self.active_cue = Some((bank_id, cue_id));
                    self.is_playing = false;
                    return true;
                }
            }
            EngineMessage::DeleteCue { bank_id, cue_id } => {
                if let Some(bank) = self.session.get_bank_mut(bank_id) {
                    bank.remove_cue(cue_id);
                }
                if self.active_cue == Some((bank_id, cue_id)) {
                    self.active_cue = None;
                    self.is_playing = false;
                }
            }
            EngineMessage::SaveProject { path } => {
                self.session.project_path = Some(path);
            }
            EngineMessage::ReplaceSession {
                session,
                active_cue,
            } => {
                self.session = *session;
                self.active_cue = active_cue;
                return self.restart();
            }
            EngineMessage::NewProject { name, sample_rate } => {
                let rate = sample_rate.unwrap_or(self.sample_rate);
                self.session = default_session(name, rate);
                self.active_cue = Some((0, 0));
                return self.restart();
            }
            EngineMessage::Play
            | EngineMessage::Pause
            | EngineMessage::Stop
            | EngineMessage::Seek(_)
            | EngineMessage::SetLoopEnabled { .. }
            | EngineMessage::SetLoopRange { .. } => {}
        }
        false
    }

    /// A new session: stop, and forget loads aimed at the old one.
    fn restart(&mut self) -> bool {
        self.is_playing = false;
        self.pending_clips.clear();
        true
    }

    fn active_cue_mut(&mut self) -> Option<&mut Cue> {
        let (bank_id, cue_id) = self.active_cue?;
        cue_mut(&mut self.session, bank_id, cue_id)
    }

    fn session_updated(&mut self) {
        let mut info = SessionInfo::from(&self.session);
        info.active_cue = self.active_cue;
        self.ui_events.push_back(UIEvent::SessionUpdated(info));
    }

    /// Compile the active cue and queue it for the audio thread. If an earlier graph is still
    /// waiting in the outbox it is replaced in place (only the latest matters), keeping its
    /// position relative to transport commands.
    fn publish(&mut self, reset: bool) {
        let active = self
            .active_cue
            .and_then(|key| Some((key, self.session.get_bank(key.0)?.get_cue(key.1)?)));
        let command = match active {
            Some((key, cue)) => Command::SetGraph {
                graph: CueGraph::build(key, cue),
                reset,
            },
            None => Command::ClearGraph,
        };
        let queued = self
            .outbox
            .iter_mut()
            .find(|c| matches!(c, Command::SetGraph { .. } | Command::ClearGraph));
        match (queued, command) {
            (Some(slot), Command::SetGraph { graph, reset }) => {
                // Restart if either asked to; a queued Clear also ends the old playback.
                let reset = reset
                    || matches!(
                        slot,
                        Command::ClearGraph | Command::SetGraph { reset: true, .. }
                    );
                *slot = Command::SetGraph { graph, reset };
            }
            (Some(slot), clear) => *slot = clear,
            (None, command) => self.outbox.push_back(command),
        }
    }

    /// Free retired graphs and pass queued commands to the audio thread, in order. A graph
    /// waits while too many are in flight.
    fn flush(&mut self) {
        while self.garbage.pop().is_some() {
            self.graphs_in_flight -= 1;
        }
        while let Some(command) = self.outbox.pop_front() {
            let is_graph = matches!(command, Command::SetGraph { .. });
            if is_graph && self.graphs_in_flight >= MAX_GRAPHS_IN_FLIGHT {
                self.outbox.push_front(command);
                break;
            }
            match self.commands.push(command) {
                Ok(()) => self.graphs_in_flight += usize::from(is_graph),
                Err(command) => {
                    self.outbox.push_front(command);
                    break;
                }
            }
        }
    }
}

/// A session containing one loaded bank with one empty cue (IDs 0/0).
fn default_session(name: String, sample_rate: u32) -> Session {
    let mut session = Session::new(name);
    session.global_settings.sample_rate = sample_rate;
    let mut bank = Bank::new(0, "Default Bank".to_string(), LoadPriority::Essential);
    bank.add_cue(Cue::new(0, "Default Cue".to_string(), sample_rate));
    session.add_bank(bank);
    let _ = session.load_bank(0);
    session
}

fn cue_mut(session: &mut Session, bank_id: BankId, cue_id: CueId) -> Option<&mut Cue> {
    session.get_bank_mut(bank_id)?.get_cue_mut(cue_id)
}

fn find_element_mut(cue: &mut Cue, element_id: u64) -> Option<&mut Element> {
    cue.layers
        .iter_mut()
        .flat_map(|l| l.elements.iter_mut())
        .find(|e| e.id == element_id)
}
