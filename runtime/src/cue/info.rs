use crate::{
    cue::{
        Cue, CueId, CueRule, Enter, Jump, Leave, Marker, SfxSettings, StingerSettings, TempoMarker,
    },
    layer::LayerInfo,
};

/// Information about a cue for the DAW interface
#[derive(Debug, Clone)]
pub struct CueInfo {
    pub id: CueId,
    pub name: String,
    pub layers: Vec<LayerInfo>,
    pub duration_samples: u64,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
    pub markers: Vec<Marker>,
    pub jumps: Vec<Jump>,
    pub tempo: Vec<TempoMarker>,
    pub leave: Leave,
    pub enter: Enter,
    pub stinger: StingerSettings,
    pub sfx: SfxSettings,
    pub rules: Vec<CueRule>,
    pub bus: String,
}

impl From<&Cue> for CueInfo {
    fn from(cue: &Cue) -> Self {
        Self {
            id: cue.id,
            name: cue.name.clone(),
            layers: cue.layers.iter().map(LayerInfo::from).collect(),
            duration_samples: cue.duration_samples(),
            loop_enabled: cue.loop_enabled,
            loop_start: cue.loop_start,
            loop_end: cue.loop_end,
            markers: cue.markers.clone(),
            jumps: cue.jumps.clone(),
            tempo: cue.tempo.clone(),
            leave: cue.leave.clone(),
            enter: cue.enter.clone(),
            stinger: cue.stinger.clone(),
            sfx: cue.sfx.clone(),
            rules: cue.rules.clone(),
            bus: cue.bus.clone(),
        }
    }
}
