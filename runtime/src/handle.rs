//! The control side of the engine: owns the editable session and feeds the audio thread.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use ringbuf::traits::{Consumer, Producer};
use ringbuf::{HeapCons, HeapProd};

use crate::assets::{AssetLoader, AudioData, LoadQueue};
use crate::cue::{
    CueRule, Enter, EnterAt, ExitAt, Jump, Leave, Marker, StingerAt, StingerSettings, TempoMarker,
};
use crate::element::{Clip, CrossfadeCurve, Element, ElementType};
use crate::engine::{Command, EngineEvent, Garbage};
use crate::graph::ElementActivity;
use crate::graph::{CueGraph, ParamSlot};
use crate::layer::{Effect, Layer, VolumeCurve};
use crate::session::parameter::effective_value;
use crate::voice::{EntryPlan, ExitPlan, MAIN_VOICE, Plan, StingerPlan, VoiceId};
use crate::{
    Bank, BankId, Cue, CueId, Ducking, LoadPriority, ParameterDef, ParameterInfo, Session,
    SessionInfo, StateGroup, StateVoice,
};

/// Most graphs and preview sounds that may be queued for, held by, or waiting to come back
/// from the audio thread at once. The garbage queue holds this many, so the audio thread can
/// always return one without freeing it itself.
pub(crate) const MAX_IN_FLIGHT: usize = 48;

/// Most edits that can be undone.
const MAX_UNDO_STEPS: usize = 100;

/// Edits of the same thing (a fader, a dragged element) that follow each other within this
/// time undo as one step.
const UNDO_COALESCE: Duration = Duration::from_secs(1);

/// Highest clip gain, in decibels.
pub const MAX_CLIP_GAIN_DB: f32 = 24.0;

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
    RenameLayer {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        new_name: String,
    },
    /// Remove a layer with all its elements.
    DeleteLayer {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
    },
    /// Move a layer to position `new_index` among the cue's layers (clamped to the last).
    MoveLayer {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        new_index: usize,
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
    /// Replace a layer's effects (in the order the sound goes through them).
    SetLayerEffects {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        effects: Vec<Effect>,
    },
    /// Add a marker to a cue.
    AddMarker {
        bank_id: BankId,
        cue_id: CueId,
        name: String,
        position: u64,
    },
    /// Rename or move a marker.
    SetMarker {
        bank_id: BankId,
        cue_id: CueId,
        marker_id: u64,
        name: String,
        position: u64,
    },
    DeleteMarker {
        bank_id: BankId,
        cue_id: CueId,
        marker_id: u64,
    },
    /// Add a tempo marker: from `position` on, beats at `bpm` in bars of the metre.
    AddTempoMarker {
        bank_id: BankId,
        cue_id: CueId,
        position: u64,
        bpm: f64,
        beats_per_bar: u32,
        beat_unit: u32,
    },
    /// Change a tempo marker (the one with `tempo.id`).
    SetTempoMarker {
        bank_id: BankId,
        cue_id: CueId,
        tempo: TempoMarker,
    },
    DeleteTempoMarker {
        bank_id: BankId,
        cue_id: CueId,
        tempo_id: u64,
    },
    /// Add a jump region (looping always, until set otherwise) from `start` to `end`.
    AddJump {
        bank_id: BankId,
        cue_id: CueId,
        start: u64,
        end: u64,
    },
    /// Change a jump region (the one with `jump.id`).
    SetJump {
        bank_id: BankId,
        cue_id: CueId,
        jump: Jump,
    },
    DeleteJump {
        bank_id: BankId,
        cue_id: CueId,
        jump_id: u64,
    },
    /// Set how a change to another cue leaves this cue.
    SetCueLeave {
        bank_id: BankId,
        cue_id: CueId,
        leave: Leave,
    },
    /// Set how a change to this cue enters it.
    SetCueEnter {
        bank_id: BankId,
        cue_id: CueId,
        enter: Enter,
    },
    /// Set how this cue plays as a stinger.
    SetCueStinger {
        bank_id: BankId,
        cue_id: CueId,
        stinger: StingerSettings,
    },
    /// Add a rule for changes from this cue to cue `to` (using the cues' own settings until
    /// set otherwise).
    AddCueRule {
        bank_id: BankId,
        cue_id: CueId,
        to: (BankId, CueId),
    },
    /// Replace this cue's rule at `index`.
    SetCueRule {
        bank_id: BankId,
        cue_id: CueId,
        index: usize,
        rule: CueRule,
    },
    DeleteCueRule {
        bank_id: BankId,
        cue_id: CueId,
        index: usize,
    },
    /// Change a voice's cue as a game does: the playing cue carries on to its exit point,
    /// rings out for its tail and fades out; the new cue comes in for its pickup and enters
    /// at its entry (`entry`, or else as the rule from the old cue or the new cue's own
    /// [`Enter`] says). A rule for the pair may lead through a bridge. With the voice not
    /// playing, the cue starts at once. Not an edit. [`UIEvent::CueChanged`] reports it.
    TransitionTo {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        entry: Option<EnterAt>,
    },
    /// Start voice `voice` (a new ID, from [`AudioEngineHandle::play_alongside`]) playing a
    /// cue alongside the music, entering it as its [`Enter`] says. Not an edit.
    PlayAlongside {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
    },
    /// Play a cue once as a stinger, as voice `voice`, at the music's next moment for it (see
    /// [`StingerSettings`]). Not an edit.
    PlayStinger {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
    },
    /// Fade a voice out, as its cue's [`Leave`] says, and end it. Not an edit.
    StopVoice {
        voice: VoiceId,
    },
    /// Make a layer's volume follow an engine parameter along a curve, or with `None` stop
    /// following one. The curve's gain applies on top of the layer's volume.
    SetLayerVolumeCurve {
        bank_id: BankId,
        cue_id: CueId,
        layer_id: u64,
        curve: Option<VolumeCurve>,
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
    RenameElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        new_name: String,
    },
    /// Set an element's behavior parameters (conditional rules, crossfade curve) in the
    /// export JSON form; see [`Element::set_behavior_params`].
    SetElementBehaviorParams {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        params: Option<Value>,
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
    /// Set the gain of a clip of the active cue, in decibels (at most [`MAX_CLIP_GAIN_DB`];
    /// negative infinity silences it).
    SetClipGain {
        clip_id: u64,
        gain_db: f32,
    },
    /// Trim a clip of the active cue: place it `element_offset_samples` into its element,
    /// playing `length_samples` of its audio from `source_offset_samples`. Kept inside the
    /// audio file; the fades shorten to fit.
    SetClipTrim {
        clip_id: u64,
        element_offset_samples: u64,
        source_offset_samples: u64,
        length_samples: u64,
    },
    /// Set the fades at a clip's start and end (shortened so together they fit the clip),
    /// and their shape.
    SetClipFades {
        clip_id: u64,
        fade_in_samples: u64,
        fade_out_samples: u64,
        curve: CrossfadeCurve,
    },
    Seek(u64),
    /// Point every clip of audio file `from` (in any bank) at file `to`, and load it: for a
    /// file that went missing. If `to` cannot be read either, it is listed in
    /// [`SessionInfo::missing_files`] in turn.
    RelinkAudio {
        from: String,
        to: String,
    },
    /// Start a new pass of every element now, as if the loop had wrapped at the playhead:
    /// elements under it choose their next clip at once. For auditioning Sequential, Round
    /// Robin and Random choices.
    NextPass,
    DeleteClip(u64),
    DeleteElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    },
    /// Copy an element, clips included, onto the same layer. The copy starts
    /// `offset_samples` after the original, or with `None` right where the original ends.
    DuplicateElementInCue {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        offset_samples: Option<u64>,
        /// Make the copy a link of the original (see [`Element::link`]).
        linked: bool,
    },
    /// Stop an element sharing its contents with its links.
    UnlinkElement {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    },
    /// Add copies of elements (with their clips, sharing their audio) to a cue, each on the
    /// track at its index, adding tracks if the cue has too few. The copies get new IDs and
    /// keep their names. One undo step.
    PasteElements {
        bank_id: BankId,
        cue_id: CueId,
        elements: Vec<PastedElement>,
    },
    CreateBank {
        name: String,
        load_priority: LoadPriority,
    },
    /// Add a bank built elsewhere (e.g. imported from a file). The engine assigns its ID.
    AddBank(Box<Bank>),
    /// Read the bank's audio back into memory, in the background; `UIEvent::BankLoaded`
    /// follows when it is all there.
    LoadBank(BankId),
    /// Free the bank's audio. Its cues stay editable but silent. The bank holding the active
    /// cue cannot be unloaded.
    UnloadBank(BankId),
    DeleteBank(BankId),
    /// Set when a game loads the bank (see [`LoadPriority`]). The editor's own loading is
    /// unaffected.
    SetBankLoadPriority {
        bank_id: BankId,
        load_priority: LoadPriority,
    },
    RenameBank {
        bank_id: BankId,
        new_name: String,
    },
    CreateCue {
        bank_id: BankId,
        name: String,
    },
    /// Make a cue the one that is played and edited. Loads its bank if it is unloaded.
    SelectCue {
        bank_id: BankId,
        cue_id: CueId,
    },
    RenameCue {
        bank_id: BankId,
        cue_id: CueId,
        new_name: String,
    },
    /// Copy a cue, with everything in it, into the same bank.
    DuplicateCue {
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
    /// Set an engine parameter, read by `ExternalParamCmp` conditional rules. A parameter
    /// the session defines is kept in its range; until set it reads its default (0 without
    /// a definition). Takes effect at the audio thread's next block: while playing, the
    /// value the music reads glides there at the speeds the definition gives
    /// ([`ParameterDef::rise`]), unless `immediate`. Not an edit: values are not undone,
    /// and a new or replaced session starts with none set.
    SetParameter {
        name: String,
        value: f32,
        /// Jump to the value at once, whatever the parameter's speed (e.g. on loading a
        /// level, where the music should not sweep through the values in between).
        immediate: bool,
    },
    /// Forget the value set for a parameter, so it reads its default again.
    ResetParameter {
        name: String,
    },
    /// Define a parameter (replacing any definition it has), or with `None` remove its
    /// definition. An edit, saved with the session.
    DefineParameter {
        name: String,
        definition: Option<ParameterDef>,
    },
    /// Set the linear gain of everything the engine plays (at least 0). Glides there over a
    /// few milliseconds.
    SetMasterVolume {
        volume: f32,
    },
    /// Set how long playback takes to fade out when it stops, pauses or switches cue, and to
    /// fade in when it resumes partway through a cue, in milliseconds (0 cuts at once).
    SetFadeTime {
        ms: u32,
    },
    /// Set how the music and beds dip while the game asks ([`AudioEngineHandle::duck`]).
    SetDucking {
        duck: Ducking,
    },
    /// Set a parameter's labelled values: what a game may set it to by name.
    SetParameterLabels {
        name: String,
        labels: Vec<(String, f32)>,
    },
    /// Add a state group (on the music, with no states yet).
    AddStateGroup {
        name: String,
    },
    /// Replace the state group at `index`.
    SetStateGroup {
        index: usize,
        group: StateGroup,
    },
    DeleteStateGroup {
        index: usize,
    },
    /// Put a state group in one of its states, as a game does: its voice changes to the
    /// state's cue (see [`StateGroup`]). Unknown names are ignored. Not an edit.
    SetState {
        group: String,
        state: String,
    },
    /// Set a parameter to one of its labelled values. Unknown labels are ignored. Not an
    /// edit.
    SetParameterLabel {
        name: String,
        label: String,
    },
    /// Duck the music and beds, or let them come back (see [`AudioEngineHandle::duck`]). Not
    /// an edit.
    Duck(bool),
    /// Take back the last edit to the session. Edits sent between two
    /// [`AudioEngineHandle::poll_events`] calls undo together.
    Undo,
    /// Redo the edit last undone.
    Redo,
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

/// An element to paste: where, and what (see [`EngineMessage::PasteElements`]).
#[derive(Debug, Clone)]
pub struct PastedElement {
    /// Index of the track in the cue.
    pub track: usize,
    pub start_time_samples: u64,
    pub element: Element,
    /// The element it was copied from, to link to (see [`Element::link`]); `None` for a
    /// plain copy.
    pub link_to: Option<(BankId, CueId, u64)>,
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
    /// A voice's playhead reached a marker of its cue.
    MarkerReached {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        marker_id: u64,
        name: String,
        position: u64,
    },
    /// A voice's loop wrapped from its end to its start.
    Looped {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        from: u64,
        to: u64,
    },
    /// A jump region jumped.
    Jumped {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        jump_id: u64,
        from: u64,
        to: u64,
    },
    /// A voice's playhead passed the end of its cue's last element.
    CueEnded {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
    },
    /// A change of cue ([`EngineMessage::TransitionTo`]) happened: the voice plays this cue
    /// now, from `position`.
    CueChanged {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        position: u64,
    },
    /// A voice started playing (a bed, a stinger).
    VoiceStarted {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
    },
    /// A voice ended: stopped, its cue over, or a stinger refused (too soon after the last,
    /// or no room).
    VoiceEnded {
        voice: VoiceId,
    },
    /// A voice's playhead reached a beat of its cue's tempo map (bars from 1 across the cue,
    /// beats from 1 within the bar).
    Beat {
        voice: VoiceId,
        bank_id: BankId,
        cue_id: CueId,
        bar: u32,
        beat: u32,
        position: u64,
    },
    /// A state group was put in a state ([`EngineMessage::SetState`]).
    StateChanged {
        group: String,
        state: String,
    },
}

/// What a background load is for.
enum PendingLoad {
    /// A new clip for an element.
    Clip {
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
        element_offset_samples: u64,
        /// Adding the clip belongs to the undo step that was current when it was requested.
        joins_undo_step: bool,
    },
    /// Audio for the clips of a bank being loaded.
    BankAudio { bank_id: BankId },
    /// A sound to audition, if it is still the one asked for when it arrives.
    Preview { id: u64 },
}

/// A change of cue going through a bridge: once the voice plays `bridge`, it changes on to
/// `then`.
#[derive(Clone, Copy)]
struct Bridge {
    bridge: (BankId, CueId),
    then: (BankId, CueId),
}

/// The session as it was before an edit.
struct Snapshot {
    session: Session,
    active_cue: Option<(BankId, CueId)>,
    version: u64,
}

/// What an edit changes, for merging a run of edits to the same thing into one undo step.
#[derive(Clone, Copy, PartialEq)]
enum UndoKey {
    LayerMix(BankId, CueId, u64),
    Marker(BankId, CueId, u64),
    Jump(BankId, CueId, u64),
    Tempo(BankId, CueId, u64),
    CueLeave(BankId, CueId),
    CueEnter(BankId, CueId),
    CueStinger(BankId, CueId),
    CueRule(BankId, CueId, usize),
    LayerCurve(BankId, CueId, u64),
    LayerEffects(BankId, CueId, u64),
    MoveElement(BankId, CueId),
    MoveClip,
    ClipGain(u64),
    ClipTrim(u64),
    ClipFades(u64),
    Behavior(BankId, CueId, u64),
    LoopRange,
    /// A parameter's definition, by a hash of its name.
    Parameter(u64),
    MasterVolume,
    FadeTime,
    Ducking,
    ParameterLabels(u64),
    StateGroup(usize),
}

/// A handle to the audio engine: the UI edits through it and reads events from it.
///
/// The handle owns the editable [`Session`]. Each edit updates it, recompiles the active
/// cue into a render graph and hands that to the audio thread. Loading audio happens on
/// background threads ([`AudioEngineHandle::load_clip`]) or on whatever thread calls
/// [`AssetLoader::load`], never on the audio thread or (unless you ask) the UI thread.
pub struct AudioEngineHandle {
    commands: HeapProd<Command>,
    events: HeapCons<EngineEvent>,
    garbage: HeapCons<Garbage>,
    /// Commands not yet accepted by the audio thread, in order. Holds at most one graph and
    /// one preview command.
    outbox: VecDeque<Command>,
    /// Graphs and preview sounds sent to the audio thread and not yet back.
    in_flight: usize,
    /// The sound being auditioned (ID, file path), from the request until it ends.
    previewing: Option<(u64, String)>,
    next_preview_id: u64,
    /// The last auditioned sound, kept so auditioning it again starts at once.
    last_preview: Option<Arc<AudioData>>,
    /// Audio files whose last load failed.
    missing_files: BTreeSet<String>,
    /// What each element is doing, as last reported by the audio thread, by cue and element.
    /// Idle elements are left out.
    activity: HashMap<(BankId, CueId, u64), ElementActivity>,
    session: Session,
    active_cue: Option<(BankId, CueId)>,
    /// The cue a change of the music's cue is under way to, until the audio thread makes it.
    pending_cue: Option<(BankId, CueId)>,
    /// The voices playing besides the music, and their cues.
    voices: BTreeMap<VoiceId, (BankId, CueId)>,
    next_voice: VoiceId,
    /// Changes of cue going through a bridge: once the voice plays the bridge, it changes on
    /// to the cue after it.
    after_bridge: HashMap<VoiceId, Bridge>,
    /// Where each voice other than the music has got to, as last reported.
    voice_playheads: HashMap<VoiceId, u64>,
    /// The voices of state groups' beds, by bed name.
    beds: HashMap<String, VoiceId>,
    /// Each state group's state, as last set.
    states_now: BTreeMap<String, String>,
    /// Calls to `duck` not yet matched by `unduck`.
    duck_count: u32,
    /// Where the music's playhead has got to, as last reported.
    main_playhead: u64,
    /// The live link to an editor, once the game turns it on.
    live: Option<crate::live::LiveLink>,
    ui_events: VecDeque<UIEvent>,
    loads: LoadQueue,
    pending_loads: HashMap<u64, PendingLoad>,
    next_load_id: u64,
    pub sample_rate: u32,
    is_playing: bool,
    /// Engine parameters by name: the ID the audio thread knows them by, and the value set
    /// (none until set, or after a reset).
    params: HashMap<String, (u32, Option<f32>)>,
    /// The value the music reads, by parameter ID, for parameters gliding towards the value
    /// set (as last reported by the audio thread).
    params_gliding: HashMap<u32, f32>,
    /// Seed for the next graph's random choices.
    seed: u64,
    /// The master volume and fade length last sent to the audio thread.
    output_sent: Option<(f32, u32, Ducking)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Identifies the session's contents: every edit gives it a new number, undo and redo
    /// bring back the number of the state they restore.
    version: u64,
    next_version: u64,
    /// `version` when the session was last saved, loaded or created.
    saved_version: u64,
    /// The kind and time of the last edit, if a similar one may still join its undo step.
    last_edit: Option<(UndoKey, Instant)>,
    /// True once an edit since the last `poll_events` has started an undo step.
    undo_step_open: bool,
    join_next_edit: bool,
}

impl AudioEngineHandle {
    pub(crate) fn new(
        commands: HeapProd<Command>,
        events: HeapCons<EngineEvent>,
        garbage: HeapCons<Garbage>,
        sample_rate: u32,
    ) -> Self {
        let mut handle = Self {
            commands,
            events,
            garbage,
            outbox: VecDeque::new(),
            in_flight: 0,
            previewing: None,
            next_preview_id: 0,
            last_preview: None,
            activity: HashMap::new(),
            missing_files: BTreeSet::new(),
            session: default_session("Default Session".to_string(), sample_rate),
            active_cue: Some((0, 0)),
            pending_cue: None,
            voices: BTreeMap::new(),
            next_voice: MAIN_VOICE + 1,
            after_bridge: HashMap::new(),
            voice_playheads: HashMap::new(),
            beds: HashMap::new(),
            states_now: BTreeMap::new(),
            duck_count: 0,
            main_playhead: 0,
            live: None,
            ui_events: VecDeque::new(),
            loads: LoadQueue::new(AssetLoader::new(sample_rate)),
            pending_loads: HashMap::new(),
            next_load_id: 0,
            sample_rate,
            is_playing: false,
            params: HashMap::new(),
            params_gliding: HashMap::new(),
            seed: rand::random(),
            output_sent: None,
            undo: Vec::new(),
            redo: Vec::new(),
            version: 0,
            next_version: 1,
            saved_version: 0,
            last_edit: None,
            undo_step_open: false,
            join_next_edit: false,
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
                self.pending_cue = None;
                self.outbox.push_back(Command::Stop);
            }
            EngineMessage::TransitionTo {
                voice,
                bank_id,
                cue_id,
                entry,
            } => {
                self.after_bridge.remove(&voice);
                self.start_transition(voice, (bank_id, cue_id), entry, None);
            }
            EngineMessage::PlayAlongside {
                voice,
                bank_id,
                cue_id,
            } => self.play_alongside_as(voice, (bank_id, cue_id)),
            EngineMessage::PlayStinger {
                voice,
                bank_id,
                cue_id,
            } => self.play_stinger_as(voice, (bank_id, cue_id)),
            EngineMessage::SetState { group, state } => self.set_state_now(&group, &state),
            EngineMessage::SetParameterLabel { name, label } => {
                let value = self
                    .session
                    .parameter_labels
                    .get(&name)
                    .and_then(|labels| labels.iter().find(|(l, _)| *l == label))
                    .map(|&(_, value)| value);
                if let Some(value) = value {
                    self.send(EngineMessage::SetParameter {
                        name,
                        value,
                        immediate: false,
                    });
                }
            }
            EngineMessage::Duck(on) => {
                let was = self.duck_count > 0;
                if on {
                    self.duck_count += 1;
                } else {
                    self.duck_count = self.duck_count.saturating_sub(1);
                }
                let is = self.duck_count > 0;
                if was != is {
                    self.outbox.push_back(Command::Duck(is));
                }
            }
            EngineMessage::StopVoice { voice } => {
                let fade = self
                    .voice_cue(voice)
                    .and_then(|key| self.session.get_bank(key.0)?.get_cue(key.1))
                    .map(|cue| (cue.leave.fade_out_ms, cue.leave.fade_out_curve));
                let (ms, curve) = fade.unwrap_or((None, CrossfadeCurve::Linear));
                let fade = self.frames(ms.unwrap_or(self.session.global_settings.fade_ms));
                self.outbox
                    .push_back(Command::StopVoice { voice, fade, curve });
            }
            EngineMessage::Seek(position) => self.outbox.push_back(Command::Seek(position)),
            EngineMessage::NextPass => self.outbox.push_back(Command::NextPass),
            EngineMessage::SetParameter {
                name,
                value,
                immediate,
            } => {
                let value = match self.session.parameters.get(&name) {
                    Some(def) => def.clamp(value),
                    None if value.is_nan() => 0.0,
                    None => value,
                };
                self.store_parameter(name, Some(value), immediate);
            }
            EngineMessage::ResetParameter { name } => self.store_parameter(name, None, false),
            EngineMessage::Undo => self.step_history(true),
            EngineMessage::Redo => self.step_history(false),
            EngineMessage::SetLoopEnabled { enabled } => {
                if self.active_cue_mut().is_some() {
                    self.record_undo(None);
                }
                if let Some(cue) = self.active_cue_mut() {
                    cue.loop_enabled = enabled;
                    self.publish(false);
                    self.session_updated();
                }
            }
            EngineMessage::SetLoopRange { start, end } => {
                if self.active_cue_mut().is_some() {
                    self.record_undo(Some(UndoKey::LoopRange));
                }
                if let Some(cue) = self.active_cue_mut() {
                    let min_len = (cue.sample_rate as u64 / 100).max(1); // 10 ms
                    cue.loop_start = start;
                    cue.loop_end = end.max(start.saturating_add(min_len));
                    self.publish(false);
                    self.session_updated();
                }
            }
            edit => {
                match undo_scope(&edit) {
                    UndoScope::Step(key) => self.record_undo(key),
                    UndoScope::ClearsHistory => self.clear_history(),
                    UndoScope::None => {}
                }
                // Elements whose contents the edit changes, for their links to follow.
                let touched = self.touched_elements(&edit);
                let reset = self.apply_edit(edit);
                for element in touched {
                    self.sync_links(element);
                }
                self.tidy_links();
                self.publish(reset);
                self.session_updated();
            }
        }
        self.flush();
    }

    /// Set an engine parameter, gliding there at its speed; see
    /// [`EngineMessage::SetParameter`].
    pub fn set_parameter(&mut self, name: &str, value: f32) {
        self.send(EngineMessage::SetParameter {
            name: name.to_string(),
            value,
            immediate: false,
        });
    }

    /// Set an engine parameter, jumping there whatever its speed; see
    /// [`EngineMessage::SetParameter`].
    pub fn set_parameter_now(&mut self, name: &str, value: f32) {
        self.send(EngineMessage::SetParameter {
            name: name.to_string(),
            value,
            immediate: true,
        });
    }

    /// Forget the value set for a parameter; see [`EngineMessage::ResetParameter`].
    pub fn reset_parameter(&mut self, name: &str) {
        self.send(EngineMessage::ResetParameter {
            name: name.to_string(),
        });
    }

    /// Current value of an engine parameter: the one set, or else its default (0 for a
    /// parameter the session does not define).
    pub fn parameter(&self, name: &str) -> f32 {
        effective_value(
            self.session.parameters.get(name),
            self.params.get(name).and_then(|p| p.1),
        )
    }

    /// The parameters given a value (and not reset since), with their values. Only those the
    /// session defines or its rules read: what the editor saves as test values.
    pub fn parameters_set(&self) -> BTreeMap<String, f32> {
        let read = self.parameters_read();
        self.params
            .iter()
            .filter_map(|(name, (_, value))| Some((name, (*value)?)))
            .filter(|(name, _)| {
                self.session.parameters.contains_key(name.as_str()) || read.contains(name.as_str())
            })
            .map(|(name, value)| (name.clone(), value))
            .collect()
    }

    /// Names of the parameters read anywhere in the session: by conditional rules, or by
    /// layers whose volume follows them.
    fn parameters_read(&self) -> BTreeSet<&str> {
        let layers = self
            .session
            .banks
            .values()
            .flat_map(|bank| bank.cues.values())
            .flat_map(|cue| cue.layers.iter());
        let curves = layers
            .clone()
            .filter_map(|layer| Some(layer.volume_curve.as_ref()?.parameter.as_str()));
        let effects = layers.clone().flat_map(|layer| {
            layer
                .effects
                .iter()
                .flat_map(|e| e.follow.iter().map(|f| f.parameter.as_str()))
        });
        layers
            .flat_map(|layer| layer.elements.iter())
            .flat_map(|element| element.parameter_keys())
            .chain(curves)
            .chain(effects)
            .collect()
    }

    /// The value the music reads for a parameter now: [`Self::parameter`], or on its way
    /// there while the parameter glides (see [`ParameterDef::rise`]).
    pub fn parameter_now(&self, name: &str) -> f32 {
        self.params
            .get(name)
            .and_then(|(id, _)| self.params_gliding.get(id))
            .copied()
            .unwrap_or_else(|| self.parameter(name))
    }

    /// Record a parameter's set value (`None`: unset) and pass what it now reads as to the
    /// audio thread, which glides there unless `immediate`.
    fn store_parameter(&mut self, name: String, set: Option<f32>, immediate: bool) {
        let id = self.param_entry(&name).0;
        let value = effective_value(self.session.parameters.get(&name), set);
        self.params.insert(name, (id, set));
        self.outbox.push_back(Command::SetParam {
            id,
            value,
            immediate,
        });
        self.session_updated();
    }

    /// Make random choices (Random elements, RandomChance rules) repeatable: graphs built
    /// from now on derive their choices from `seed`. Without this every run differs.
    pub fn set_random_seed(&mut self, seed: u64) {
        self.seed = seed;
    }

    /// Whether there is an edit to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is an undone edit to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Make the next edit part of the previous undo step instead of starting one. For edits
    /// that finish an action begun in an earlier frame (e.g. adding the element for an asset
    /// drop once its layer exists). A [`AudioEngineHandle::load_clip`] called next carries
    /// this over to the moment its clip arrives.
    pub fn continue_undo_step(&mut self) {
        self.join_next_edit = true;
    }

    /// Forget every value set, so each parameter reads its default.
    fn unset_parameters(&mut self) {
        for entry in self.params.values_mut() {
            entry.1 = None;
        }
    }

    /// ID and set value of a parameter, giving it an ID if it has none yet.
    fn param_entry(&mut self, name: &str) -> (u32, Option<f32>) {
        let next_id = self.params.len() as u32;
        *self
            .params
            .entry(name.to_string())
            .or_insert((next_id, None))
    }

    /// Remember the session as it is, before an edit changes it. Edits join the current step
    /// instead when they arrive in the same frame, repeat the last kind of edit (`key`)
    /// within [`UNDO_COALESCE`], or were announced with `continue_undo_step`.
    fn record_undo(&mut self, key: Option<UndoKey>) {
        let now = Instant::now();
        let joins = !self.undo.is_empty()
            && (self.join_next_edit
                || self.undo_step_open
                || matches!((key, self.last_edit), (Some(k), Some((last, at)))
                    if k == last && now.duration_since(at) < UNDO_COALESCE));
        self.join_next_edit = false;
        self.undo_step_open = true;
        self.last_edit = key.map(|k| (k, now));
        self.redo.clear();
        let before = self.version;
        self.new_version();
        if joins {
            return;
        }
        if self.undo.len() == MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot {
            session: self.session.clone(),
            active_cue: self.active_cue,
            version: before,
        });
    }

    /// Mark the session's contents as changed.
    fn new_version(&mut self) {
        self.version = self.next_version;
        self.next_version += 1;
    }

    /// Whether the session has changed since it was last saved, loaded or created. Undoing
    /// back to the saved state makes it unmodified again.
    pub fn is_modified(&self) -> bool {
        self.version != self.saved_version
    }

    fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.join_next_edit = false;
    }

    /// Undo (`back`) or redo one step.
    fn step_history(&mut self, back: bool) {
        let popped = if back {
            self.undo.pop()
        } else {
            self.redo.pop()
        };
        let Some(snapshot) = popped else {
            return;
        };
        let Snapshot {
            mut session,
            active_cue: snapshot_cue,
            version,
        } = snapshot;
        // Where the project is saved and which banks are loaded are not edits: keep them.
        session.project_path = self.session.project_path.clone();
        let old = std::mem::replace(&mut self.session, session);
        let bank_ids: Vec<BankId> = self.session.banks.keys().copied().collect();
        for bank_id in bank_ids {
            if old.get_bank(bank_id).is_none_or(|b| b.is_loaded) {
                let _ = self.session.load_bank(bank_id);
            } else {
                let _ = self.session.unload_bank(bank_id);
            }
        }
        let current = Snapshot {
            session: old,
            active_cue: self.active_cue,
            version: std::mem::replace(&mut self.version, version),
        };
        if back {
            self.redo.push(current);
        } else {
            self.undo.push(current);
        }
        // Stay on the cue being edited if it still exists.
        let exists = |session: &Session, (bank_id, cue_id): (BankId, CueId)| {
            session
                .get_bank(bank_id)
                .is_some_and(|b| b.get_cue(cue_id).is_some())
        };
        let active = self
            .active_cue
            .filter(|&key| exists(&self.session, key))
            .or(snapshot_cue.filter(|&key| exists(&self.session, key)));
        let reset = active != self.active_cue;
        if reset {
            self.is_playing = false;
        }
        self.active_cue = active;
        if let Some((bank_id, _)) = active {
            let _ = self.session.load_bank(bank_id);
        }
        // Clips still loading were aimed at the session as it was.
        self.pending_loads.retain(|_, load| {
            matches!(
                load,
                PendingLoad::BankAudio { .. } | PendingLoad::Preview { .. }
            )
        });
        let loaded: Vec<BankId> = self.session.loaded_banks().to_vec();
        for bank_id in loaded {
            self.request_bank_audio(bank_id);
        }
        self.last_edit = None;
        self.join_next_edit = false;
        self.publish(reset);
        self.session_updated();
    }

    /// Start loading whatever audio the clips of a loaded bank lack. `finish_loads` sends
    /// `UIEvent::BankLoaded` when the last of it arrives.
    fn request_bank_audio(&mut self, bank_id: BankId) {
        let Some(bank) = self.session.get_bank_mut(bank_id) else {
            return;
        };
        let missing = bank.missing_audio();
        if missing.is_empty() {
            return;
        }
        let loader = self.loads.loader().clone();
        for path in missing {
            // Audio another bank already holds can be shared at once.
            if let Some(data) = loader.loaded(&path) {
                bank.attach_audio(&path, &data);
                continue;
            }
            let id = self.next_load_id;
            self.next_load_id += 1;
            self.pending_loads
                .insert(id, PendingLoad::BankAudio { bank_id });
            self.loads.submit(id, path);
        }
    }

    /// Mark a bank loaded and fetch its audio; `UIEvent::BankLoaded` follows now or when the
    /// audio has arrived.
    fn load_bank(&mut self, bank_id: BankId) {
        if self.session.load_bank(bank_id).is_err() {
            return;
        }
        let was_loading = self.bank_is_loading(bank_id);
        self.request_bank_audio(bank_id);
        if !was_loading && !self.bank_is_loading(bank_id) {
            self.ui_events.push_back(UIEvent::BankLoaded(bank_id));
        }
    }

    fn bank_is_loading(&self, bank_id: BankId) -> bool {
        self.pending_loads
            .values()
            .any(|load| matches!(load, PendingLoad::BankAudio { bank_id: b } if *b == bank_id))
    }

    /// Audition the audio file at `path`: play it from its start alongside the cue, whatever
    /// the transport does, in place of any sound being auditioned. A file not yet in memory
    /// is loaded in the background first; failure is reported with
    /// [`UIEvent::ClipLoadFailed`].
    pub fn preview(&mut self, path: &str) {
        let id = self.next_preview_id;
        self.next_preview_id += 1;
        self.previewing = Some((id, path.to_string()));
        let in_memory = self
            .last_preview
            .clone()
            .filter(|audio| audio.path() == path)
            .or_else(|| self.loads.loader().loaded(path));
        match in_memory {
            Some(audio) => self.queue_preview(Command::StartPreview { id, audio }),
            None => {
                let load_id = self.next_load_id;
                self.next_load_id += 1;
                self.pending_loads
                    .insert(load_id, PendingLoad::Preview { id });
                self.loads.submit(load_id, path.to_string());
            }
        }
    }

    /// What an element is doing in playback: its pass number and the clips it chooses now.
    /// Kept while paused; idle (the default) before it plays and after a stop.
    pub fn element_activity(
        &self,
        bank_id: BankId,
        cue_id: CueId,
        element_id: u64,
    ) -> ElementActivity {
        self.activity
            .get(&(bank_id, cue_id, element_id))
            .copied()
            .unwrap_or_default()
    }

    /// Stop auditioning.
    pub fn stop_preview(&mut self) {
        if self.previewing.take().is_some() {
            self.queue_preview(Command::StopPreview);
        }
    }

    /// The file being auditioned (from [`Self::preview`] until it ends or is stopped).
    pub fn previewing(&self) -> Option<&str> {
        self.previewing.as_ref().map(|p| p.1.as_str())
    }

    /// Queue a preview command in place of any still waiting: only the latest matters.
    fn queue_preview(&mut self, command: Command) {
        self.outbox
            .retain(|c| !matches!(c, Command::StartPreview { .. } | Command::StopPreview));
        self.outbox.push_back(command);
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
        self.pending_loads.insert(
            id,
            PendingLoad::Clip {
                bank_id,
                cue_id,
                element_id,
                element_offset_samples,
                joins_undo_step: std::mem::take(&mut self.join_next_edit),
            },
        );
        self.loads.submit(id, path.to_string());
    }

    /// Number of audio files still loading (clips being added, banks being loaded).
    pub fn loads_in_progress(&self) -> usize {
        self.pending_loads.len()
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
        while let Some(event) = self.events.try_pop() {
            match event {
                EngineEvent::Playhead(p) => {
                    playhead = Some(p);
                    self.main_playhead = p;
                }
                EngineEvent::Param { id, value, moving } => {
                    if moving {
                        self.params_gliding.insert(id, value);
                    } else {
                        self.params_gliding.remove(&id);
                    }
                }
                EngineEvent::OutputUnavailable(reason) => {
                    self.ui_events.push_back(UIEvent::OutputUnavailable(reason))
                }
                EngineEvent::Activity {
                    cue: (bank_id, cue_id),
                    element,
                    activity,
                } => {
                    let key = (bank_id, cue_id, element);
                    if activity == ElementActivity::default() {
                        self.activity.remove(&key);
                    } else {
                        self.activity.insert(key, activity);
                    }
                }
                EngineEvent::Marker {
                    voice,
                    cue,
                    id,
                    position,
                } => {
                    let name = self
                        .session
                        .get_bank(cue.0)
                        .and_then(|b| b.get_cue(cue.1))
                        .and_then(|c| c.markers.iter().find(|m| m.id == id))
                        .map_or_else(String::new, |m| m.name.clone());
                    self.ui_events.push_back(UIEvent::MarkerReached {
                        voice,
                        bank_id: cue.0,
                        cue_id: cue.1,
                        marker_id: id,
                        name,
                        position,
                    });
                }
                EngineEvent::Looped {
                    voice,
                    cue,
                    from,
                    to,
                } => self.ui_events.push_back(UIEvent::Looped {
                    voice,
                    bank_id: cue.0,
                    cue_id: cue.1,
                    from,
                    to,
                }),
                EngineEvent::Jumped {
                    voice,
                    cue,
                    id,
                    from,
                    to,
                } => self.ui_events.push_back(UIEvent::Jumped {
                    voice,
                    bank_id: cue.0,
                    cue_id: cue.1,
                    jump_id: id,
                    from,
                    to,
                }),
                EngineEvent::CueEnded { voice, cue } => {
                    self.ui_events.push_back(UIEvent::CueEnded {
                        voice,
                        bank_id: cue.0,
                        cue_id: cue.1,
                    })
                }
                EngineEvent::CueChanged {
                    voice,
                    cue,
                    position,
                } => {
                    if voice == MAIN_VOICE {
                        // The audio thread plays the new cue: edit it from now on.
                        if self.pending_cue == Some(cue) {
                            self.pending_cue = None;
                        }
                        self.active_cue = Some(cue);
                        self.is_playing = true;
                        self.session_updated();
                    } else {
                        self.voices.insert(voice, cue);
                    }
                    self.ui_events.push_back(UIEvent::CueChanged {
                        voice,
                        bank_id: cue.0,
                        cue_id: cue.1,
                        position,
                    });
                    // Through a bridge: on to the cue after it, when the bridge ends.
                    if let Some(&Bridge { bridge, then }) = self.after_bridge.get(&voice)
                        && bridge == cue
                    {
                        self.after_bridge.remove(&voice);
                        self.start_transition(voice, then, None, Some(ExitAt::CueEnd));
                    }
                }
                EngineEvent::VoiceStarted { voice, cue } => {
                    self.voices.insert(voice, cue);
                    self.ui_events.push_back(UIEvent::VoiceStarted {
                        voice,
                        bank_id: cue.0,
                        cue_id: cue.1,
                    });
                }
                EngineEvent::Beat {
                    voice,
                    cue,
                    bar,
                    beat,
                    position,
                } => self.ui_events.push_back(UIEvent::Beat {
                    voice,
                    bank_id: cue.0,
                    cue_id: cue.1,
                    bar,
                    beat,
                    position,
                }),
                EngineEvent::VoicePlayhead { voice, position } => {
                    self.voice_playheads.insert(voice, position);
                }
                EngineEvent::VoiceEnded { voice } => {
                    self.voices.remove(&voice);
                    self.voice_playheads.remove(&voice);
                    self.beds.retain(|_, v| *v != voice);
                    self.after_bridge.remove(&voice);
                    self.ui_events.push_back(UIEvent::VoiceEnded { voice });
                }
                EngineEvent::PreviewEnded(id) => {
                    if self.previewing.as_ref().is_some_and(|p| p.0 == id) {
                        self.previewing = None;
                    }
                }
            }
        }
        if let Some(p) = playhead {
            self.ui_events.push_back(UIEvent::UpdatePlayhead(p));
        }
        self.finish_loads();
        self.flush();
        self.undo_step_open = false;
        if self.live.as_mut().is_some_and(|live| live.due()) {
            let snapshot = self.live_snapshot();
            if let Some(live) = &self.live {
                live.send(&snapshot);
            }
        }
        self.ui_events.drain(..)
    }

    /// Put audio whose background loads have finished where it was wanted.
    fn finish_loads(&mut self) {
        let mut changed = false;
        while let Some(done) = self.loads.try_recv() {
            // Gone if the session was replaced meanwhile.
            let Some(target) = self.pending_loads.remove(&done.id) else {
                continue;
            };
            let data = match done.result {
                Ok(data) => Some(data),
                Err(e) => {
                    // Audio for a bank's clips is only worth reporting if a clip still
                    // wants it (a relink or a deletion may have come first).
                    let wanted = match &target {
                        PendingLoad::BankAudio { .. } => self
                            .session
                            .banks
                            .values()
                            .any(|b| b.uses_audio(&done.path)),
                        _ => true,
                    };
                    if wanted {
                        self.ui_events.push_back(UIEvent::ClipLoadFailed {
                            path: done.path.clone(),
                            error: e.to_string(),
                        });
                    }
                    None
                }
            };
            match target {
                PendingLoad::Clip {
                    bank_id,
                    cue_id,
                    element_id,
                    element_offset_samples,
                    joins_undo_step,
                } => {
                    let Some(data) = data else {
                        continue;
                    };
                    if find_element(&self.session, bank_id, cue_id, element_id).is_none() {
                        continue;
                    }
                    if joins_undo_step {
                        self.continue_undo_step();
                    }
                    self.record_undo(None);
                    let mut clip = Clip::new(data, element_offset_samples);
                    changed |= self.add_clip(bank_id, cue_id, element_id, &mut clip);
                    self.sync_links((bank_id, cue_id, element_id));
                }
                PendingLoad::Preview { id } => match data {
                    Some(audio) if self.previewing.as_ref().is_some_and(|p| p.0 == id) => {
                        self.queue_preview(Command::StartPreview { id, audio });
                    }
                    None if self.previewing.as_ref().is_some_and(|p| p.0 == id) => {
                        self.previewing = None;
                    }
                    _ => {}
                },
                PendingLoad::BankAudio { bank_id } => {
                    // Missing only while a clip still uses it: a relink or a deletion may
                    // have come first.
                    let used = self
                        .session
                        .banks
                        .values()
                        .any(|b| b.uses_audio(&done.path));
                    match &data {
                        None if used => changed |= self.missing_files.insert(done.path.clone()),
                        _ => changed |= self.missing_files.remove(&done.path),
                    }
                    if let Some(data) = data
                        && let Some(bank) = self.session.get_bank_mut(bank_id)
                        && bank.is_loaded
                    {
                        changed |= bank.attach_audio(&done.path, &data);
                    }
                    if !self.bank_is_loading(bank_id) {
                        self.ui_events.push_back(UIEvent::BankLoaded(bank_id));
                        changed = true;
                    }
                }
            }
        }
        if changed {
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
        // An unloaded bank holds no audio: the clip gets its audio when the bank is loaded.
        if self.session.get_bank(bank_id).is_some_and(|b| !b.is_loaded) {
            clip.data = None;
        }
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
            EngineMessage::RenameLayer {
                bank_id,
                cue_id,
                layer_id,
                new_name,
            } => {
                if let Some(layer) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.get_layer_mut(layer_id))
                {
                    layer.name = new_name;
                }
            }
            EngineMessage::DeleteLayer {
                bank_id,
                cue_id,
                layer_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.layers.retain(|l| l.id != layer_id);
                }
            }
            EngineMessage::MoveLayer {
                bank_id,
                cue_id,
                layer_id,
                new_index,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id)
                    && let Some(index) = cue.layers.iter().position(|l| l.id == layer_id)
                {
                    let layer = cue.layers.remove(index);
                    let new_index = new_index.min(cue.layers.len());
                    cue.layers.insert(new_index, layer);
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
            EngineMessage::SetLayerEffects {
                bank_id,
                cue_id,
                layer_id,
                effects,
            } => {
                if let Some(layer) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.get_layer_mut(layer_id))
                {
                    layer.effects = effects;
                }
            }
            EngineMessage::AddMarker {
                bank_id,
                cue_id,
                name,
                position,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let id = cue.next_marker_id();
                    cue.markers.push(Marker { id, name, position });
                }
            }
            EngineMessage::SetMarker {
                bank_id,
                cue_id,
                marker_id,
                name,
                position,
            } => {
                if let Some(marker) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.markers.iter_mut().find(|m| m.id == marker_id))
                {
                    marker.name = name;
                    marker.position = position;
                }
            }
            EngineMessage::DeleteMarker {
                bank_id,
                cue_id,
                marker_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.markers.retain(|m| m.id != marker_id);
                }
            }
            EngineMessage::AddTempoMarker {
                bank_id,
                cue_id,
                position,
                bpm,
                beats_per_bar,
                beat_unit,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let id = cue.next_tempo_id();
                    cue.tempo.push(TempoMarker {
                        id,
                        position,
                        bpm: if bpm.is_finite() && bpm > 0.0 {
                            bpm
                        } else {
                            120.0
                        },
                        beats_per_bar: beats_per_bar.max(1),
                        beat_unit: beat_unit.max(1),
                    });
                }
            }
            EngineMessage::SetTempoMarker {
                bank_id,
                cue_id,
                tempo,
            } => {
                if let Some(slot) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.tempo.iter_mut().find(|t| t.id == tempo.id))
                {
                    let bpm = if tempo.bpm.is_finite() && tempo.bpm > 0.0 {
                        tempo.bpm
                    } else {
                        slot.bpm
                    };
                    *slot = TempoMarker {
                        bpm,
                        beats_per_bar: tempo.beats_per_bar.max(1),
                        beat_unit: tempo.beat_unit.max(1),
                        ..tempo
                    };
                }
            }
            EngineMessage::DeleteTempoMarker {
                bank_id,
                cue_id,
                tempo_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.tempo.retain(|t| t.id != tempo_id);
                }
            }
            EngineMessage::AddJump {
                bank_id,
                cue_id,
                start,
                end,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let id = cue.next_jump_id();
                    cue.jumps.push(Jump::new(id, start, end));
                }
            }
            EngineMessage::SetJump {
                bank_id,
                cue_id,
                jump,
            } => {
                if let Some(slot) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.jumps.iter_mut().find(|j| j.id == jump.id))
                {
                    let (start, end) = (jump.start.min(jump.end), jump.start.max(jump.end));
                    *slot = Jump { start, end, ..jump };
                }
            }
            EngineMessage::DeleteJump {
                bank_id,
                cue_id,
                jump_id,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.jumps.retain(|j| j.id != jump_id);
                }
            }
            EngineMessage::SetCueLeave {
                bank_id,
                cue_id,
                leave,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.leave = leave;
                }
            }
            EngineMessage::SetCueEnter {
                bank_id,
                cue_id,
                enter,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.enter = enter;
                }
            }
            EngineMessage::SetCueStinger {
                bank_id,
                cue_id,
                stinger,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.stinger = stinger;
                }
            }
            EngineMessage::AddCueRule {
                bank_id,
                cue_id,
                to,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.rules.push(CueRule {
                        to,
                        leave: None,
                        enter: None,
                        bridge: None,
                    });
                }
            }
            EngineMessage::SetCueRule {
                bank_id,
                cue_id,
                index,
                rule,
            } => {
                if let Some(slot) =
                    cue_mut(&mut self.session, bank_id, cue_id).and_then(|c| c.rules.get_mut(index))
                {
                    *slot = rule;
                }
            }
            EngineMessage::DeleteCueRule {
                bank_id,
                cue_id,
                index,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id)
                    && index < cue.rules.len()
                {
                    cue.rules.remove(index);
                }
            }
            EngineMessage::SetLayerVolumeCurve {
                bank_id,
                cue_id,
                layer_id,
                curve,
            } => {
                if let Some(layer) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| c.get_layer_mut(layer_id))
                {
                    layer.volume_curve = curve;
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
            EngineMessage::RelinkAudio { from, to } => {
                let name = std::path::Path::new(&to)
                    .file_name()
                    .map_or_else(|| to.clone(), |n| n.to_string_lossy().into_owned());
                for bank in self.session.banks.values_mut() {
                    bank.relink_audio(&from, &to, &name);
                }
                self.missing_files.remove(&from);
                let loaded: Vec<BankId> = self.session.loaded_banks().to_vec();
                for bank_id in loaded {
                    self.request_bank_audio(bank_id);
                }
            }
            EngineMessage::RenameElementInCue {
                bank_id,
                cue_id,
                element_id,
                new_name,
            } => {
                if let Some(element) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| find_element_mut(c, element_id))
                {
                    element.name = new_name;
                }
            }
            EngineMessage::SetElementBehaviorParams {
                bank_id,
                cue_id,
                element_id,
                params,
            } => {
                if let Some(element) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| find_element_mut(c, element_id))
                {
                    element.set_behavior_params(params);
                }
            }
            EngineMessage::SetClipGain { clip_id, gain_db } => {
                if let Some(clip) = self.active_clip_mut(clip_id) {
                    clip.set_gain_db(if gain_db.is_nan() {
                        0.0
                    } else {
                        gain_db.min(MAX_CLIP_GAIN_DB)
                    });
                }
            }
            EngineMessage::SetClipTrim {
                clip_id,
                element_offset_samples,
                source_offset_samples,
                length_samples,
            } => {
                if let Some(clip) = self.active_clip_mut(clip_id) {
                    clip.element_offset_samples = element_offset_samples;
                    clip.set_trim(source_offset_samples, length_samples);
                }
            }
            EngineMessage::SetClipFades {
                clip_id,
                fade_in_samples,
                fade_out_samples,
                curve,
            } => {
                if let Some(clip) = self.active_clip_mut(clip_id) {
                    clip.set_fades(fade_in_samples, fade_out_samples);
                    clip.fade_curve = curve;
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
                    let new_element_id = move_target(cue, clip_id, new_element_id);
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
            EngineMessage::UnlinkElement {
                bank_id,
                cue_id,
                element_id,
            } => {
                if let Some(element) = cue_mut(&mut self.session, bank_id, cue_id)
                    .and_then(|c| find_element_mut(c, element_id))
                {
                    element.link = None;
                }
                self.tidy_links();
            }
            EngineMessage::DuplicateElementInCue {
                bank_id,
                cue_id,
                element_id,
                offset_samples,
                linked,
            } => {
                let link = linked.then(|| self.link_of((bank_id, cue_id, element_id)));
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id)
                    && let Some(original) = cue
                        .layers
                        .iter()
                        .flat_map(|l| l.elements.iter())
                        .find(|e| e.id == element_id)
                        .cloned()
                {
                    let id = cue.next_element_id();
                    let mut copy =
                        original.duplicate(id, format!("{} Copy", original.name), || {
                            cue.next_clip_id()
                        });
                    copy.start_time_samples = original
                        .start_time_samples
                        .saturating_add(offset_samples.unwrap_or(original.duration_samples));
                    copy.link = link.flatten();
                    if copy.link.is_some() {
                        copy.name = original.name.clone();
                    }
                    if let Some(layer) = cue.get_layer_mut(original.layer_id) {
                        layer.elements.push(copy);
                    }
                }
            }
            EngineMessage::PasteElements {
                bank_id,
                cue_id,
                elements,
            } => {
                // Linked pastes share their originals' link (given one if they have none).
                let links: Vec<Option<u64>> = elements
                    .iter()
                    .map(|p| p.link_to.and_then(|key| self.link_of(key)))
                    .collect();
                let sources: Vec<(BankId, CueId, u64)> =
                    elements.iter().filter_map(|p| p.link_to).collect();
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    let tracks = elements.iter().map(|e| e.track + 1).max().unwrap_or(0);
                    while cue.layers.len() < tracks {
                        let id = cue.next_layer_id();
                        let name = format!("Layer {}", cue.layers.len());
                        cue.layers.push(Layer::new(id, name));
                    }
                    for (pasted, link) in elements.into_iter().zip(links) {
                        let id = cue.next_element_id();
                        let source = &pasted.element;
                        let mut copy =
                            source.duplicate(id, source.name.clone(), || cue.next_clip_id());
                        let layer = &mut cue.layers[pasted.track];
                        copy.layer_id = layer.id;
                        copy.start_time_samples = pasted.start_time_samples;
                        copy.link = link;
                        layer.elements.push(copy);
                    }
                }
                // The links take their originals' contents as they are now.
                for source in sources {
                    self.sync_links(source);
                }
            }
            EngineMessage::DefineParameter { name, definition } => match definition {
                Some(def) => {
                    self.session.parameters.insert(
                        name,
                        ParameterDef::new(def.default, def.min, def.max)
                            .with_speed(def.rise, def.fall),
                    );
                }
                None => {
                    self.session.parameters.remove(&name);
                }
            },
            EngineMessage::CreateBank {
                name,
                load_priority,
            } => {
                let id = self.session.allocate_bank_id();
                self.session.add_bank(Bank::new(id, name, load_priority));
                // An empty bank has nothing to load.
                let _ = self.session.load_bank(id);
            }
            EngineMessage::AddBank(mut bank) => {
                bank.id = self.session.allocate_bank_id();
                // Its links are its own: new IDs, so none joins an element of another bank.
                let mut renumbered: HashMap<u64, u64> = HashMap::new();
                let elements = bank
                    .cues
                    .values_mut()
                    .flat_map(|c| c.layers.iter_mut())
                    .flat_map(|l| l.elements.iter_mut());
                for element in elements {
                    if let Some(link) = &mut element.link {
                        *link = *renumbered.entry(*link).or_insert_with(|| {
                            self.session.next_link_id += 1;
                            self.session.next_link_id - 1
                        });
                    }
                }
                self.session.add_bank(*bank);
            }
            EngineMessage::LoadBank(bank_id) => self.load_bank(bank_id),
            EngineMessage::UnloadBank(bank_id) => {
                let active = matches!(self.active_cue, Some((b, _)) if b == bank_id);
                if !active && self.session.unload_bank(bank_id).is_ok() {
                    // Undo history must not keep the audio alive either.
                    for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
                        if let Some(bank) = snapshot.session.get_bank_mut(bank_id) {
                            bank.release_audio();
                        }
                    }
                    self.pending_loads.retain(
                        |_, load| !matches!(load, PendingLoad::BankAudio { bank_id: b } if *b == bank_id),
                    );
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
            EngineMessage::SetBankLoadPriority {
                bank_id,
                load_priority,
            } => {
                if let Some(bank) = self.session.get_bank_mut(bank_id) {
                    bank.load_priority = load_priority;
                }
            }
            EngineMessage::SetMasterVolume { volume } => {
                self.session.global_settings.master_volume = if volume.is_nan() {
                    1.0
                } else {
                    volume.max(0.0)
                };
            }
            EngineMessage::SetFadeTime { ms } => self.session.global_settings.fade_ms = ms,
            EngineMessage::SetDucking { duck } => self.session.global_settings.duck = duck,
            EngineMessage::SetParameterLabels { name, labels } => {
                if labels.is_empty() {
                    self.session.parameter_labels.remove(&name);
                } else {
                    self.session.parameter_labels.insert(name, labels);
                }
            }
            EngineMessage::AddStateGroup { name } => {
                self.session.state_groups.push(StateGroup::new(name));
            }
            EngineMessage::SetStateGroup { index, group } => {
                if let Some(slot) = self.session.state_groups.get_mut(index) {
                    *slot = group;
                }
            }
            EngineMessage::DeleteStateGroup { index } => {
                if index < self.session.state_groups.len() {
                    self.session.state_groups.remove(index);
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
                    self.pending_cue = None;
                    if self.session.get_bank(bank_id).is_some_and(|b| !b.is_loaded) {
                        self.load_bank(bank_id);
                    }
                    return true;
                }
            }
            EngineMessage::RenameCue {
                bank_id,
                cue_id,
                new_name,
            } => {
                if let Some(cue) = cue_mut(&mut self.session, bank_id, cue_id) {
                    cue.name = new_name;
                }
            }
            EngineMessage::DuplicateCue { bank_id, cue_id } => {
                if let Some(bank) = self.session.get_bank_mut(bank_id)
                    && let Some(mut copy) = bank.get_cue(cue_id).cloned()
                {
                    copy.id = bank.allocate_cue_id();
                    copy.name = format!("{} Copy", copy.name);
                    bank.add_cue(copy);
                }
            }
            EngineMessage::DeleteCue { bank_id, cue_id } => {
                if let Some(bank) = self.session.get_bank_mut(bank_id) {
                    bank.remove_cue(cue_id);
                }
                self.forget_cues_in_rules(|key| key == (bank_id, cue_id));
                for group in &mut self.session.state_groups {
                    for state in &mut group.states {
                        if state.cue == Some((bank_id, cue_id)) {
                            state.cue = None;
                        }
                    }
                }
                if self.active_cue == Some((bank_id, cue_id)) {
                    self.active_cue = None;
                    self.is_playing = false;
                }
            }
            EngineMessage::SaveProject { path } => {
                self.session.project_path = Some(path);
                self.saved_version = self.version;
            }
            EngineMessage::ReplaceSession {
                session,
                active_cue,
            } => {
                self.session = *session;
                self.active_cue = active_cue;
                self.unset_parameters();
                self.new_version();
                self.saved_version = self.version;
                return self.restart();
            }
            EngineMessage::NewProject { name, sample_rate } => {
                let rate = sample_rate.unwrap_or(self.sample_rate);
                self.session = default_session(name, rate);
                self.active_cue = Some((0, 0));
                self.unset_parameters();
                self.new_version();
                self.saved_version = self.version;
                return self.restart();
            }
            EngineMessage::Play
            | EngineMessage::Pause
            | EngineMessage::Stop
            | EngineMessage::Seek(_)
            | EngineMessage::NextPass
            | EngineMessage::SetLoopEnabled { .. }
            | EngineMessage::SetLoopRange { .. }
            | EngineMessage::SetParameter { .. }
            | EngineMessage::ResetParameter { .. }
            | EngineMessage::TransitionTo { .. }
            | EngineMessage::PlayAlongside { .. }
            | EngineMessage::PlayStinger { .. }
            | EngineMessage::StopVoice { .. }
            | EngineMessage::SetState { .. }
            | EngineMessage::SetParameterLabel { .. }
            | EngineMessage::Duck(_)
            | EngineMessage::Undo
            | EngineMessage::Redo => {}
        }
        false
    }

    /// A new session: stop, and forget loads aimed at the old one.
    fn restart(&mut self) -> bool {
        self.is_playing = false;
        self.pending_cue = None;
        self.after_bridge.clear();
        self.beds.clear();
        self.states_now.clear();
        // Beds and stingers of the old session end with it.
        if !self.voices.is_empty() {
            self.outbox.push_back(Command::Stop);
        }
        self.missing_files.clear();
        self.pending_loads
            .retain(|_, load| matches!(load, PendingLoad::Preview { .. }));
        // A session built elsewhere may have banks marked loaded whose clips lack audio.
        let loaded: Vec<BankId> = self.session.loaded_banks().to_vec();
        for bank_id in loaded {
            self.request_bank_audio(bank_id);
        }
        // Background banks load now, as does the bank of the cue to play.
        let mut to_load: Vec<BankId> = self
            .session
            .banks
            .values()
            .filter(|b| !b.is_loaded)
            .filter(|b| {
                b.load_priority == LoadPriority::Background
                    || self.active_cue.is_some_and(|(active, _)| active == b.id)
            })
            .map(|b| b.id)
            .collect();
        to_load.sort_unstable();
        for bank_id in to_load {
            self.load_bank(bank_id);
        }
        true
    }

    fn active_cue_mut(&mut self) -> Option<&mut Cue> {
        let (bank_id, cue_id) = self.active_cue?;
        cue_mut(&mut self.session, bank_id, cue_id)
    }

    fn session_updated(&mut self) {
        let mut info = SessionInfo::from(&self.session);
        info.active_cue = self.active_cue;
        let read = self.parameters_read();
        let names: BTreeSet<&str> = read
            .iter()
            .copied()
            .chain(self.session.parameters.keys().map(String::as_str))
            .chain(self.session.parameter_labels.keys().map(String::as_str))
            .collect();
        info.parameters = names
            .into_iter()
            .map(|name| ParameterInfo {
                name: name.to_string(),
                value: self.parameter(name),
                is_set: self.params.get(name).is_some_and(|p| p.1.is_some()),
                definition: self.session.parameters.get(name).copied(),
                labels: self
                    .session
                    .parameter_labels
                    .get(name)
                    .cloned()
                    .unwrap_or_default(),
                is_read: read.contains(name),
            })
            .collect();
        info.can_undo = self.can_undo();
        info.can_redo = self.can_redo();
        info.modified = self.is_modified();
        // Files no clip uses any more (deleted, relinked) are not missing.
        let banks = &self.session.banks;
        self.missing_files
            .retain(|path| banks.values().any(|b| b.uses_audio(path)));
        info.missing_files = self.missing_files.iter().cloned().collect();
        self.ui_events.push_back(UIEvent::SessionUpdated(info));
    }

    /// Compile the active cue and queue it for the audio thread. If an earlier graph is still
    /// waiting in the outbox it is replaced in place (only the latest matters), keeping its
    /// position relative to transport commands.
    fn publish(&mut self, reset: bool) {
        // Forget the activity of elements that are gone (their IDs may come back after undo).
        let session = &self.session;
        self.activity.retain(|&(bank_id, cue_id, element_id), _| {
            session
                .get_bank(bank_id)
                .and_then(|b| b.get_cue(cue_id))
                .is_some_and(|cue| {
                    cue.layers
                        .iter()
                        .any(|l| l.elements.iter().any(|e| e.id == element_id))
                })
        });
        // Each graph gets its own seed (an LCG step), so a cue never repeats its choices.
        self.seed = self
            .seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let command = match self.active_cue.and_then(|key| self.build_graph(key)) {
            Some(graph) => Command::SetGraph { graph, reset },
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
        let settings = &self.session.global_settings;
        let output = (settings.master_volume, settings.fade_ms, settings.duck);
        if self.output_sent != Some(output) {
            self.output_sent = Some(output);
            self.outbox.push_back(Command::SetOutput {
                master_volume: output.0,
                fade_ms: output.1,
                duck: output.2,
            });
        }
    }

    /// Compile cue `key` for the audio thread, if it exists. Each graph gets its own seed (an
    /// LCG step), so a cue never repeats its choices.
    fn build_graph(&mut self, key: (BankId, CueId)) -> Option<Box<CueGraph>> {
        self.seed = self
            .seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let cue = self.session.get_bank(key.0)?.get_cue(key.1)?;
        let params = &mut self.params;
        let definitions = &self.session.parameters;
        Some(CueGraph::build(key, cue, self.seed, &mut |name| {
            let next_id = params.len() as u32;
            let (id, set) = *params.entry(name.to_string()).or_insert((next_id, None));
            let definition = definitions.get(name);
            let slot = ParamSlot::new(id, effective_value(definition, set));
            match definition {
                Some(def) => slot.with_speed(def.rise, def.fall),
                None => slot,
            }
        }))
    }

    /// Change the music's cue as a game does; see [`EngineMessage::TransitionTo`].
    pub fn transition_to(&mut self, bank_id: BankId, cue_id: CueId) {
        self.transition_voice(MAIN_VOICE, bank_id, cue_id);
    }

    /// Change a voice's cue as a game does; see [`EngineMessage::TransitionTo`].
    pub fn transition_voice(&mut self, voice: VoiceId, bank_id: BankId, cue_id: CueId) {
        self.send(EngineMessage::TransitionTo {
            voice,
            bank_id,
            cue_id,
            entry: None,
        });
    }

    /// Start a cue playing alongside the music (an ambience bed, say); see
    /// [`EngineMessage::PlayAlongside`]. Returns the new voice, for
    /// [`Self::transition_voice`] and [`Self::stop_voice`].
    pub fn play_alongside(&mut self, bank_id: BankId, cue_id: CueId) -> VoiceId {
        let voice = self.new_voice_id();
        self.send(EngineMessage::PlayAlongside {
            voice,
            bank_id,
            cue_id,
        });
        voice
    }

    /// Play a cue once as a stinger over the music; see [`EngineMessage::PlayStinger`].
    /// Returns its voice ([`UIEvent::VoiceEnded`] reports it refused, if it is).
    pub fn play_stinger(&mut self, bank_id: BankId, cue_id: CueId) -> VoiceId {
        let voice = self.new_voice_id();
        self.send(EngineMessage::PlayStinger {
            voice,
            bank_id,
            cue_id,
        });
        voice
    }

    /// Fade a voice out and end it; see [`EngineMessage::StopVoice`].
    pub fn stop_voice(&mut self, voice: VoiceId) {
        self.send(EngineMessage::StopVoice { voice });
    }

    /// Put a state group in one of its states, as a game does; see
    /// [`EngineMessage::SetState`].
    pub fn set_state(&mut self, group: &str, state: &str) {
        self.send(EngineMessage::SetState {
            group: group.to_string(),
            state: state.to_string(),
        });
    }

    /// The state a group was last set to.
    pub fn state(&self, group: &str) -> Option<&str> {
        self.states_now.get(group).map(String::as_str)
    }

    /// Every group's state, as last set, by group name.
    pub fn states(&self) -> &BTreeMap<String, String> {
        &self.states_now
    }

    /// Set a parameter to one of its labelled values, gliding there at its speed; see
    /// [`EngineMessage::SetParameterLabel`].
    pub fn set_parameter_label(&mut self, name: &str, label: &str) {
        self.send(EngineMessage::SetParameterLabel {
            name: name.to_string(),
            label: label.to_string(),
        });
    }

    /// Duck the music and beds (not stingers) as the session's [`Ducking`] says, until a
    /// matching [`Self::unduck`]: calls nest, so overlapping lines of dialogue each duck and
    /// unduck.
    pub fn duck(&mut self) {
        self.send(EngineMessage::Duck(true));
    }

    /// Undo one [`Self::duck`]; the music comes back up when none is left.
    pub fn unduck(&mut self) {
        self.send(EngineMessage::Duck(false));
    }

    /// Whether the music is ducked.
    pub fn is_ducked(&self) -> bool {
        self.duck_count > 0
    }

    /// Let an editor on this machine watch what the engine plays: listen on `127.0.0.1:port`
    /// (0: a free port) and send connected editors a snapshot several times a second, from
    /// [`Self::poll_events`]. Read-only: nothing comes back. Returns the port.
    pub fn enable_live_link(&mut self, port: u16) -> std::io::Result<u16> {
        if let Some(live) = &self.live {
            return Ok(live.port);
        }
        let live = crate::live::LiveLink::start(port)?;
        let port = live.port;
        self.live = Some(live);
        Ok(port)
    }

    /// What the live link reports: the voices, parameters, states and the music's choices.
    pub fn live_snapshot(&self) -> crate::live::LiveSnapshot {
        use file_format::live::{LiveElement, LiveParameter, LiveVoice};
        let names = |key: (BankId, CueId)| {
            let bank = self.session.get_bank(key.0);
            let cue = bank.and_then(|b| b.get_cue(key.1));
            (
                bank.map_or_else(String::new, |b| b.name.clone()),
                cue.map_or_else(String::new, |c| c.name.clone()),
            )
        };
        let mut voices = Vec::new();
        if let Some(key) = self.active_cue {
            let (bank, cue) = names(key);
            voices.push(LiveVoice {
                voice: MAIN_VOICE,
                bank,
                cue,
                playhead: self.main_playhead,
                playing: self.is_playing,
            });
        }
        for (&voice, &key) in &self.voices {
            let (bank, cue) = names(key);
            voices.push(LiveVoice {
                voice,
                bank,
                cue,
                playhead: self.voice_playheads.get(&voice).copied().unwrap_or(0),
                playing: true,
            });
        }
        let read = self.parameters_read();
        let names_read: BTreeSet<&str> = read
            .iter()
            .copied()
            .chain(self.session.parameters.keys().map(String::as_str))
            .collect();
        let parameters = names_read
            .into_iter()
            .map(|name| LiveParameter {
                name: name.to_string(),
                value: self.parameter(name),
                now: self.parameter_now(name),
            })
            .collect();
        let elements = self
            .active_cue
            .and_then(|key| Some((key, self.session.get_bank(key.0)?.get_cue(key.1)?)))
            .map(|(key, cue)| {
                cue.layers
                    .iter()
                    .flat_map(|l| l.elements.iter())
                    .filter_map(|element| {
                        let clips = self.chosen_clips(key.0, key.1, element.id);
                        (!clips.is_empty()).then(|| LiveElement {
                            name: element.name.clone(),
                            clips,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        crate::live::LiveSnapshot {
            session: self.session.name.clone(),
            sample_rate: self.sample_rate,
            voices,
            parameters,
            states: self
                .states_now
                .iter()
                .map(|(g, s)| (g.clone(), s.clone()))
                .collect(),
            ducked: self.duck_count > 0,
            elements,
        }
    }

    /// The first element of a cue named `name`, if any.
    pub fn find_element(&self, bank_id: BankId, cue_id: CueId, name: &str) -> Option<u64> {
        let cue = self.session.get_bank(bank_id)?.get_cue(cue_id)?;
        cue.layers
            .iter()
            .flat_map(|l| l.elements.iter())
            .find(|e| e.name == name)
            .map(|e| e.id)
    }

    /// The names of the clips an element is playing now (none while the playhead is outside
    /// it or it has not played).
    pub fn chosen_clips(&self, bank_id: BankId, cue_id: CueId, element_id: u64) -> Vec<String> {
        let activity = self.element_activity(bank_id, cue_id, element_id);
        find_element(&self.session, bank_id, cue_id, element_id)
            .map(|element| {
                element
                    .clips
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i < 64 && activity.clips & (1 << i) != 0)
                    .map(|(_, clip)| clip.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Where a voice's playhead has got to (the music's, as `UIEvent::UpdatePlayhead`
    /// reports it; others' after each block). `None` for a voice not playing.
    pub fn playhead(&self, voice: VoiceId) -> Option<u64> {
        if voice == MAIN_VOICE {
            self.active_cue.map(|_| self.main_playhead)
        } else {
            self.voice_playheads.get(&voice).copied()
        }
    }

    /// Change a state group's voice to the cue of its state `state`.
    fn set_state_now(&mut self, group: &str, state: &str) {
        let Some(found) = self.session.state_groups.iter().find(|g| g.name == group) else {
            return;
        };
        let Some(named) = found.states.iter().find(|s| s.name == state) else {
            return;
        };
        let (voice, cue) = (found.voice.clone(), named.cue);
        self.states_now.insert(group.to_string(), state.to_string());
        self.ui_events.push_back(UIEvent::StateChanged {
            group: group.to_string(),
            state: state.to_string(),
        });
        match (voice, cue) {
            (StateVoice::Music, Some(cue)) => {
                self.after_bridge.remove(&MAIN_VOICE);
                self.start_transition(MAIN_VOICE, cue, None, None);
            }
            (StateVoice::Music, None) => {}
            (StateVoice::Bed(bed), Some(cue)) => match self.beds.get(&bed).copied() {
                Some(voice) => {
                    self.after_bridge.remove(&voice);
                    self.start_transition(voice, cue, None, None);
                }
                None => {
                    let voice = self.new_voice_id();
                    self.beds.insert(bed, voice);
                    self.play_alongside_as(voice, cue);
                }
            },
            (StateVoice::Bed(bed), None) => {
                if let Some(voice) = self.beds.remove(&bed) {
                    self.send(EngineMessage::StopVoice { voice });
                }
            }
        }
    }

    /// The voices playing besides the music, with their cues, by ID.
    pub fn voices(&self) -> &BTreeMap<VoiceId, (BankId, CueId)> {
        &self.voices
    }

    fn new_voice_id(&mut self) -> VoiceId {
        let id = self.next_voice;
        self.next_voice += 1;
        id
    }

    /// The cue a voice plays, as far as the handle knows.
    fn voice_cue(&self, voice: VoiceId) -> Option<(BankId, CueId)> {
        if voice == MAIN_VOICE {
            self.active_cue
        } else {
            self.voices.get(&voice).copied()
        }
    }

    /// `ms` milliseconds in frames at the engine rate.
    fn frames(&self, ms: u32) -> u64 {
        ms as u64 * self.sample_rate as u64 / 1000
    }

    /// Load the bank of cue `key` if it is unloaded.
    fn ensure_loaded(&mut self, key: (BankId, CueId)) {
        if self.session.get_bank(key.0).is_some_and(|b| !b.is_loaded) {
            self.load_bank(key.0);
        }
    }

    /// The positions of the markers of cue `key` (of name `named`, if given), sorted.
    fn marker_points(&self, key: Option<(BankId, CueId)>, named: Option<&String>) -> Vec<u64> {
        let mut points: Vec<u64> = key
            .and_then(|k| self.session.get_bank(k.0)?.get_cue(k.1))
            .map(|c| {
                c.markers
                    .iter()
                    .filter(|m| named.is_none_or(|n| *n == m.name))
                    .map(|m| m.position)
                    .collect()
            })
            .unwrap_or_default();
        points.sort_unstable();
        points
    }

    /// The link of element `key`, giving it a new one if it has none (`None` if it does not
    /// exist).
    fn link_of(&mut self, key: (BankId, CueId, u64)) -> Option<u64> {
        let next = self.session.next_link_id;
        let element =
            cue_mut(&mut self.session, key.0, key.1).and_then(|c| find_element_mut(c, key.2))?;
        let link = *element.link.get_or_insert(next);
        if link == next {
            self.session.next_link_id += 1;
        }
        Some(link)
    }

    /// The elements (of the active cue for clip edits) whose contents `edit` changes.
    fn touched_elements(&self, edit: &EngineMessage) -> Vec<(BankId, CueId, u64)> {
        use EngineMessage as M;
        let holding = |clip_id: u64| -> Option<(BankId, CueId, u64)> {
            let (bank_id, cue_id) = self.active_cue?;
            let cue = self.session.get_bank(bank_id)?.get_cue(cue_id)?;
            cue.layers
                .iter()
                .flat_map(|l| l.elements.iter())
                .find(|e| e.clips.iter().any(|c| c.id == clip_id))
                .map(|e| (bank_id, cue_id, e.id))
        };
        match edit {
            M::AddClip {
                bank_id,
                cue_id,
                element_id,
                ..
            }
            | M::SetElementTypeInCue {
                bank_id,
                cue_id,
                element_id,
                ..
            }
            | M::SetElementBehaviorParams {
                bank_id,
                cue_id,
                element_id,
                ..
            }
            | M::RenameElementInCue {
                bank_id,
                cue_id,
                element_id,
                ..
            } => vec![(*bank_id, *cue_id, *element_id)],
            M::SetClipGain { clip_id, .. }
            | M::SetClipTrim { clip_id, .. }
            | M::SetClipFades { clip_id, .. }
            | M::DeleteClip(clip_id) => holding(*clip_id).into_iter().collect(),
            M::MoveClip {
                clip_id,
                new_element_id,
                ..
            } => {
                let mut touched: Vec<_> = holding(*clip_id).into_iter().collect();
                if let Some((bank_id, cue_id)) = self.active_cue
                    && let Some(cue) = self
                        .session
                        .get_bank(bank_id)
                        .and_then(|b| b.get_cue(cue_id))
                {
                    let target = (bank_id, cue_id, move_target(cue, *clip_id, *new_element_id));
                    if !touched.contains(&target) {
                        touched.push(target);
                    }
                }
                touched
            }
            _ => Vec::new(),
        }
    }

    /// Copy element `key`'s contents (name, type, behavior, clips) to its links.
    fn sync_links(&mut self, key: (BankId, CueId, u64)) {
        let Some(source) = self
            .session
            .get_bank(key.0)
            .and_then(|b| b.get_cue(key.1))
            .and_then(|c| find_element_in(c, key.2))
            .filter(|e| e.link.is_some())
            .cloned()
        else {
            return;
        };
        for bank in self.session.banks.values_mut() {
            for cue in bank.cues.values_mut() {
                let here = (bank.id, cue.id);
                let targets: Vec<u64> = cue
                    .layers
                    .iter()
                    .flat_map(|l| l.elements.iter())
                    .filter(|e| e.link == source.link && (here, e.id) != ((key.0, key.1), key.2))
                    .map(|e| e.id)
                    .collect();
                for target in targets {
                    // New clip IDs for clips the target has fewer of.
                    let have = find_element_in(cue, target).map_or(0, |e| e.clips.len());
                    let fresh: Vec<u64> = (have..source.clips.len())
                        .map(|_| cue.next_clip_id())
                        .collect();
                    let Some(element) = find_element_mut(cue, target) else {
                        continue;
                    };
                    element.name = source.name.clone();
                    element.element_type = source.element_type;
                    element.set_behavior_params(source.behavior_params.clone());
                    let mut fresh = fresh.into_iter();
                    let clips: Vec<Clip> = source
                        .clips
                        .iter()
                        .enumerate()
                        .map(|(i, clip)| {
                            let id = element
                                .clips
                                .get(i)
                                .map(|c| c.id)
                                .or_else(|| fresh.next())
                                .unwrap_or(0);
                            let mut copy = clip.clone();
                            copy.id = id;
                            copy.element_id = target;
                            copy
                        })
                        .collect();
                    element.clips = clips;
                }
            }
        }
    }

    /// Drop the link of any element left with no other.
    fn tidy_links(&mut self) {
        let mut counts: HashMap<u64, usize> = HashMap::new();
        let elements = self
            .session
            .banks
            .values()
            .flat_map(|b| b.cues.values())
            .flat_map(|c| c.layers.iter())
            .flat_map(|l| l.elements.iter());
        for link in elements.filter_map(|e| e.link) {
            *counts.entry(link).or_default() += 1;
        }
        if counts.values().all(|&n| n > 1) {
            return;
        }
        for element in self
            .session
            .banks
            .values_mut()
            .flat_map(|b| b.cues.values_mut())
            .flat_map(|c| c.layers.iter_mut())
            .flat_map(|l| l.elements.iter_mut())
        {
            if element.link.is_some_and(|l| counts.get(&l) == Some(&1)) {
                element.link = None;
            }
        }
    }

    /// The positions of the beats (or only the bar lines) of cue `key`'s tempo map.
    fn beat_points(&self, key: Option<(BankId, CueId)>, bars: bool) -> Vec<u64> {
        key.and_then(|k| self.session.get_bank(k.0)?.get_cue(k.1))
            .map(|cue| {
                cue.beats(cue.beat_horizon())
                    .into_iter()
                    .filter(|b| !bars || b.beat == 1)
                    .map(|b| b.position)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Start a change of `voice` to cue `to`: by the rule from the voice's cue to `to` if
    /// there is one, else the two cues' own settings; through the rule's bridge if it names
    /// one. `exit` replaces the leaving cue's exit (a bridge plays to its end).
    fn start_transition(
        &mut self,
        voice: VoiceId,
        to: (BankId, CueId),
        entry: Option<EnterAt>,
        exit: Option<ExitAt>,
    ) {
        let from = self.voice_cue(voice);
        let from_cue = from.and_then(|k| self.session.get_bank(k.0)?.get_cue(k.1));
        let rule = from_cue
            .and_then(|c| c.rules.iter().find(|r| r.to == to))
            .cloned();
        let mut leave = rule
            .as_ref()
            .and_then(|r| r.leave.clone())
            .or_else(|| from_cue.map(|c| c.leave.clone()))
            .unwrap_or_default();
        if let Some(exit) = exit {
            leave.exit = exit;
        }
        // Through a bridge: change to the bridge first, and on to `to` once it plays.
        let bridge = rule.as_ref().and_then(|r| r.bridge).filter(|&b| b != to);
        let target = bridge.unwrap_or(to);
        if let Some(bridge) = bridge {
            self.after_bridge.insert(voice, Bridge { bridge, then: to });
        }
        let rule_enter = rule
            .as_ref()
            .filter(|_| bridge.is_none())
            .and_then(|r| r.enter.clone());
        self.ensure_loaded(target);
        let Some(target_cue) = self
            .session
            .get_bank(target.0)
            .and_then(|b| b.get_cue(target.1))
        else {
            return;
        };
        let mut enter = rule_enter.unwrap_or_else(|| target_cue.enter.clone());
        if let Some(entry) = entry {
            enter.entry = entry;
        }
        let entry = target_cue.entry_position(&enter.entry);
        // The pickup: from its marker up to the entry (none if the marker is not before it).
        let pickup = match (entry, &enter.pickup_from) {
            (Some(at), Some(name)) => target_cue
                .marker_position(name)
                .map_or(0, |from| at.saturating_sub(from)),
            _ => 0,
        };
        let exit = match &leave.exit {
            ExitAt::Now => ExitPlan::Now,
            ExitAt::NextMarker { named } => {
                let points = self.marker_points(from, named.as_ref());
                if points.is_empty() {
                    ExitPlan::Now
                } else {
                    ExitPlan::At(points.into())
                }
            }
            ExitAt::NextBeat | ExitAt::NextBar => {
                let points = self.beat_points(from, leave.exit == ExitAt::NextBar);
                if points.is_empty() {
                    ExitPlan::Now
                } else {
                    ExitPlan::At(points.into())
                }
            }
            ExitAt::LoopEnd => ExitPlan::LoopEnd,
            ExitAt::CueEnd => ExitPlan::CueEnd,
        };
        let entry = match entry {
            Some(position) => EntryPlan::Position(position),
            None => EntryPlan::SamePosition,
        };
        let (fade_in, fade_out, tail) = (
            self.frames(enter.fade_in_ms),
            leave.fade_out_ms.map(|ms| self.frames(ms)),
            self.frames(leave.tail_ms),
        );
        let Some(graph) = self.build_graph(target) else {
            return;
        };
        let plan = Box::new(Plan {
            graph: Some(graph),
            exit,
            entry,
            pickup,
            fade_in,
            fade_in_curve: enter.fade_in_curve,
            fade_out,
            fade_out_curve: leave.fade_out_curve,
            tail,
            now: None,
        });
        self.outbox.push_back(Command::Transition { voice, plan });
        if voice == MAIN_VOICE {
            self.pending_cue = Some(to);
            self.is_playing = true;
        }
    }

    /// Start voice `voice` playing cue `key`, entering it as its own settings say.
    fn play_alongside_as(&mut self, voice: VoiceId, key: (BankId, CueId)) {
        self.ensure_loaded(key);
        let Some(cue) = self.session.get_bank(key.0).and_then(|b| b.get_cue(key.1)) else {
            return;
        };
        let position = cue.entry_position(&cue.enter.entry).unwrap_or(0);
        let (fade_in, curve) = (self.frames(cue.enter.fade_in_ms), cue.enter.fade_in_curve);
        let Some(graph) = self.build_graph(key) else {
            return;
        };
        self.outbox.push_back(Command::StartVoice {
            voice,
            graph,
            position,
            fade_in,
            curve,
        });
    }

    /// Play cue `key` once as a stinger, as voice `voice`, at the music's next marker its
    /// settings ask for.
    fn play_stinger_as(&mut self, voice: VoiceId, key: (BankId, CueId)) {
        self.ensure_loaded(key);
        let Some(cue) = self.session.get_bank(key.0).and_then(|b| b.get_cue(key.1)) else {
            return;
        };
        let stinger = cue.stinger.clone();
        let points: Box<[u64]> = match &stinger.at {
            StingerAt::Now => Box::new([]),
            StingerAt::NextMarker { named } => {
                self.marker_points(self.active_cue, named.as_ref()).into()
            }
            StingerAt::NextBeat | StingerAt::NextBar => self
                .beat_points(self.active_cue, stinger.at == StingerAt::NextBar)
                .into(),
        };
        let not_within = self.frames(stinger.not_within_ms);
        let Some(graph) = self.build_graph(key) else {
            return;
        };
        self.outbox
            .push_back(Command::PlayStinger(Box::new(StingerPlan {
                voice,
                graph: Some(graph),
                points,
                not_within,
            })));
    }

    /// Drop rules changing to cues that `gone` matches, and bridges through them.
    fn forget_cues_in_rules(&mut self, gone: impl Fn((BankId, CueId)) -> bool) {
        for bank in self.session.banks.values_mut() {
            for cue in bank.cues.values_mut() {
                cue.rules.retain(|r| !gone(r.to));
                for rule in &mut cue.rules {
                    if rule.bridge.is_some_and(&gone) {
                        rule.bridge = None;
                    }
                }
            }
        }
    }

    /// The cue a change of cue is under way to, if one is waiting for its exit point.
    pub fn pending_cue(&self) -> Option<(BankId, CueId)> {
        self.pending_cue
    }

    /// Free retired graphs and pass queued commands to the audio thread, in order. A graph
    /// waits while too many are in flight.
    fn flush(&mut self) {
        while let Some(garbage) = self.garbage.try_pop() {
            self.in_flight -= 1;
            if let Garbage::Preview(audio) = garbage {
                self.last_preview = Some(audio);
            }
        }
        while let Some(command) = self.outbox.pop_front() {
            // Each graph and preview sound comes back once, through the garbage queue.
            // A change of cue or a stinger comes back as two: its graph and the rest.
            let comes_back = match command {
                Command::SetGraph { .. }
                | Command::StartVoice { .. }
                | Command::StartPreview { .. } => 1,
                Command::Transition { .. } | Command::PlayStinger(_) => 2,
                _ => 0,
            };
            if comes_back > 0 && self.in_flight + comes_back > MAX_IN_FLIGHT {
                self.outbox.push_front(command);
                break;
            }
            match self.commands.try_push(command) {
                Ok(()) => self.in_flight += comes_back,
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

impl AudioEngineHandle {
    /// A clip of the active cue, by ID.
    fn active_clip_mut(&mut self, clip_id: u64) -> Option<&mut Clip> {
        self.active_cue_mut()?
            .layers
            .iter_mut()
            .flat_map(|l| l.elements.iter_mut())
            .find_map(|e| e.find_clip_mut(clip_id))
    }
}

fn cue_mut(session: &mut Session, bank_id: BankId, cue_id: CueId) -> Option<&mut Cue> {
    session.get_bank_mut(bank_id)?.get_cue_mut(cue_id)
}

fn find_element(
    session: &Session,
    bank_id: BankId,
    cue_id: CueId,
    element_id: u64,
) -> Option<&Element> {
    session
        .get_bank(bank_id)?
        .get_cue(cue_id)?
        .layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .find(|e| e.id == element_id)
}

/// How an edit relates to the undo history.
enum UndoScope {
    /// It can be undone; the key (if any) lets a run of such edits merge into one step.
    Step(Option<UndoKey>),
    /// It starts a new session: earlier steps no longer apply.
    ClearsHistory,
    /// It is not an edit to the session's content.
    None,
}

fn undo_scope(message: &EngineMessage) -> UndoScope {
    use EngineMessage as M;
    let key = match message {
        M::SelectCue { .. }
        | M::SaveProject { .. }
        | M::LoadBank(_)
        | M::UnloadBank(_)
        | M::TransitionTo { .. }
        | M::PlayAlongside { .. }
        | M::PlayStinger { .. }
        | M::StopVoice { .. }
        | M::SetState { .. }
        | M::SetParameterLabel { .. }
        | M::Duck(_) => {
            return UndoScope::None;
        }
        M::ReplaceSession { .. } | M::NewProject { .. } => return UndoScope::ClearsHistory,
        M::SetLayerMix {
            bank_id,
            cue_id,
            layer_id,
            ..
        } => Some(UndoKey::LayerMix(*bank_id, *cue_id, *layer_id)),
        M::SetLayerVolumeCurve {
            bank_id,
            cue_id,
            layer_id,
            ..
        } => Some(UndoKey::LayerCurve(*bank_id, *cue_id, *layer_id)),
        M::SetMarker {
            bank_id,
            cue_id,
            marker_id,
            ..
        } => Some(UndoKey::Marker(*bank_id, *cue_id, *marker_id)),
        M::SetLayerEffects {
            bank_id,
            cue_id,
            layer_id,
            ..
        } => Some(UndoKey::LayerEffects(*bank_id, *cue_id, *layer_id)),
        M::SetJump {
            bank_id,
            cue_id,
            jump,
        } => Some(UndoKey::Jump(*bank_id, *cue_id, jump.id)),
        M::SetTempoMarker {
            bank_id,
            cue_id,
            tempo,
        } => Some(UndoKey::Tempo(*bank_id, *cue_id, tempo.id)),
        M::SetCueLeave {
            bank_id, cue_id, ..
        } => Some(UndoKey::CueLeave(*bank_id, *cue_id)),
        M::SetCueEnter {
            bank_id, cue_id, ..
        } => Some(UndoKey::CueEnter(*bank_id, *cue_id)),
        M::SetCueStinger {
            bank_id, cue_id, ..
        } => Some(UndoKey::CueStinger(*bank_id, *cue_id)),
        M::SetCueRule {
            bank_id,
            cue_id,
            index,
            ..
        } => Some(UndoKey::CueRule(*bank_id, *cue_id, *index)),
        M::MoveElementInCue {
            bank_id, cue_id, ..
        } => Some(UndoKey::MoveElement(*bank_id, *cue_id)),
        M::MoveClip { .. } => Some(UndoKey::MoveClip),
        M::SetMasterVolume { .. } => Some(UndoKey::MasterVolume),
        M::SetFadeTime { .. } => Some(UndoKey::FadeTime),
        M::SetDucking { .. } => Some(UndoKey::Ducking),
        M::SetParameterLabels { name, .. } => {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            name.hash(&mut hasher);
            Some(UndoKey::ParameterLabels(hasher.finish()))
        }
        M::SetStateGroup { index, .. } => Some(UndoKey::StateGroup(*index)),
        M::SetClipGain { clip_id, .. } => Some(UndoKey::ClipGain(*clip_id)),
        M::SetClipTrim { clip_id, .. } => Some(UndoKey::ClipTrim(*clip_id)),
        M::SetClipFades { clip_id, .. } => Some(UndoKey::ClipFades(*clip_id)),
        M::SetElementBehaviorParams {
            bank_id,
            cue_id,
            element_id,
            ..
        } => Some(UndoKey::Behavior(*bank_id, *cue_id, *element_id)),
        M::DefineParameter { name, .. } => {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            name.hash(&mut hasher);
            Some(UndoKey::Parameter(hasher.finish()))
        }
        _ => None,
    };
    UndoScope::Step(key)
}

/// Where a move of clip `clip_id` of `cue` to element `to` puts it. Linked elements share
/// their contents, so a move into a linked copy of the clip's own element is a move within it
/// (to the place dropped on), which the copies then follow.
fn move_target(cue: &Cue, clip_id: u64, to: u64) -> u64 {
    let elements = || cue.layers.iter().flat_map(|l| l.elements.iter());
    let from = elements().find(|e| e.clips.iter().any(|c| c.id == clip_id));
    let target_link = elements().find(|e| e.id == to).and_then(|e| e.link);
    match from {
        Some(from) if from.link.is_some() && from.link == target_link => from.id,
        _ => to,
    }
}

fn find_element_in(cue: &Cue, element_id: u64) -> Option<&Element> {
    cue.layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .find(|e| e.id == element_id)
}

fn find_element_mut(cue: &mut Cue, element_id: u64) -> Option<&mut Element> {
    cue.layers
        .iter_mut()
        .flat_map(|l| l.elements.iter_mut())
        .find(|e| e.id == element_id)
}
