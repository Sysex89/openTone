use crate::cue::timeline::{
    Beat, CueRule, Enter, EnterAt, Jump, Leave, Marker, SfxSettings, StingerSettings, TempoMarker,
};
use crate::layer::Layer;

/// Unique identifier for a cue
pub type CueId = u64;

/// A complete triggerable audio event: layers of elements on one timeline, with an optional
/// loop range. This is the editable model; the transport (playhead, playing) belongs to the
/// engine.
#[derive(Clone, Debug)]
pub struct Cue {
    pub id: CueId,
    pub name: String,
    pub layers: Vec<Layer>,
    pub sample_rate: u32,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
    /// Named points on the timeline, in no particular order.
    pub markers: Vec<Marker>,
    /// Regions that loop or jump while a condition holds.
    pub jumps: Vec<Jump>,
    /// The tempo map: beats and bars from each marker on.
    pub tempo: Vec<TempoMarker>,
    /// How a change to another cue leaves this one.
    pub leave: Leave,
    /// How a change to this cue enters it.
    pub enter: Enter,
    /// How it plays as a stinger.
    pub stinger: StingerSettings,
    /// How it plays when triggered as an SFX via `play_sfx`.
    pub sfx: SfxSettings,
    /// How changes to particular cues go, in place of the cues' own settings.
    pub rules: Vec<CueRule>,
    /// Name of the mixer bus this cue routes through (default `"Music"`).
    pub bus: String,

    // Counters for generating IDs
    layer_id_counter: u64,
    element_id_counter: u64,
    clip_id_counter: u64,
    marker_id_counter: u64,
    jump_id_counter: u64,
    tempo_id_counter: u64,
}

impl Cue {
    /// Create a new cue
    pub fn new(id: CueId, name: String, sample_rate: u32) -> Self {
        Self {
            id,
            name,
            layers: Vec::new(),
            sample_rate,
            loop_enabled: false,
            loop_start: 0,
            loop_end: 0,
            markers: Vec::new(),
            jumps: Vec::new(),
            tempo: Vec::new(),
            leave: Leave::default(),
            enter: Enter::default(),
            stinger: StingerSettings::default(),
            sfx: SfxSettings::default(),
            rules: Vec::new(),
            bus: crate::session::DEFAULT_MUSIC_BUS.to_string(),
            layer_id_counter: 0,
            element_id_counter: 0,
            clip_id_counter: 0,
            marker_id_counter: 0,
            jump_id_counter: 0,
            tempo_id_counter: 0,
        }
    }

    /// Generate a new marker ID
    pub fn next_marker_id(&mut self) -> u64 {
        let id = self.marker_id_counter;
        self.marker_id_counter += 1;
        id
    }

    /// Generate a new jump region ID
    pub fn next_jump_id(&mut self) -> u64 {
        let id = self.jump_id_counter;
        self.jump_id_counter += 1;
        id
    }

    /// Generate a new tempo marker ID
    pub fn next_tempo_id(&mut self) -> u64 {
        let id = self.tempo_id_counter;
        self.tempo_id_counter += 1;
        id
    }

    /// Replace the tempo map with the markers of a file, positions passed through `scale`.
    pub fn set_tempo_from_file(
        &mut self,
        tempo: &[opentone_format::project::model::CueTempo],
        scale: impl Fn(u64) -> u64,
    ) {
        self.tempo = Vec::new();
        for t in tempo {
            let id = self.next_tempo_id();
            self.tempo.push(TempoMarker::from_file(id, t, &scale));
        }
    }

    /// The beats of the cue's tempo map before `end`.
    pub fn beats(&self, end: u64) -> Vec<Beat> {
        crate::cue::timeline::beats(&self.tempo, self.sample_rate, end)
    }

    /// How far its beats are worth laying out: past its end, its loop and its jump regions
    /// (which may jump on a beat).
    pub fn beat_horizon(&self) -> u64 {
        let jumps = self.jumps.iter().map(|j| j.end).max().unwrap_or(0);
        self.duration_samples()
            .max(self.loop_end)
            .max(jumps)
            .saturating_add(1)
    }

    /// Position of the earliest marker named `name`, if any.
    pub fn marker_position(&self, name: &str) -> Option<u64> {
        self.markers
            .iter()
            .filter(|m| m.name == name)
            .map(|m| m.position)
            .min()
    }

    /// Where a change to this cue enters it, by `entry`: `None` for dynamic positions
    /// (`SamePosition` or `ResumePosition`) resolved on the audio thread.
    pub fn entry_position(&self, entry: &EnterAt) -> Option<u64> {
        match entry {
            EnterAt::Start => Some(0),
            EnterAt::Marker(name) => Some(self.marker_position(name).unwrap_or(0)),
            EnterAt::SamePosition | EnterAt::ResumePosition => None,
        }
    }

    /// Generate a new layer ID
    pub fn next_layer_id(&mut self) -> u64 {
        let id = self.layer_id_counter;
        self.layer_id_counter += 1;
        id
    }

    /// Generate a new element ID
    pub fn next_element_id(&mut self) -> u64 {
        let id = self.element_id_counter;
        self.element_id_counter += 1;
        id
    }

    /// Generate a new clip ID
    pub fn next_clip_id(&mut self) -> u64 {
        let id = self.clip_id_counter;
        self.clip_id_counter += 1;
        id
    }

    /// Add a layer to the cue
    pub fn add_layer(&mut self, mut layer: Layer) {
        layer.id = self.next_layer_id();
        self.layers.push(layer);
    }

    /// Remove a layer by ID
    pub fn remove_layer(&mut self, layer_id: u64) -> Option<Layer> {
        if let Some(pos) = self.layers.iter().position(|l| l.id == layer_id) {
            Some(self.layers.remove(pos))
        } else {
            None
        }
    }

    /// Get a layer by ID
    pub fn get_layer(&self, layer_id: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == layer_id)
    }

    /// Get a mutable layer by ID
    pub fn get_layer_mut(&mut self, layer_id: u64) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == layer_id)
    }

    /// Calculate the total duration of the cue
    pub fn duration_samples(&self) -> u64 {
        self.layers
            .iter()
            .map(|layer| layer.duration_samples())
            .max()
            .unwrap_or(0)
    }
}
