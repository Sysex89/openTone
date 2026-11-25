use crate::{
    cue::trigger::TriggerParameters,
    cue::{Cue, CueId, PlaybackState},
    layer::LayerInfo,
};

/// Information about a cue for the DAW interface
#[derive(Debug, Clone)]
pub struct CueInfo {
    pub id: CueId,
    pub name: String,
    pub layers: Vec<LayerInfo>,
    pub trigger_params: TriggerParameters,
    pub playback_state: PlaybackState,
    pub playhead: u64,
    pub duration_samples: u64,
    pub loop_enabled: bool,
    pub loop_start: u64,
    pub loop_end: u64,
}

impl From<&Cue> for CueInfo {
    fn from(cue: &Cue) -> Self {
        Self {
            id: cue.id,
            name: cue.name.clone(),
            layers: cue.layers.iter().map(LayerInfo::from).collect(),
            trigger_params: cue.trigger_params.clone(),
            playback_state: cue.playback_state,
            playhead: cue.playhead,
            duration_samples: cue.duration_samples(),
            loop_enabled: cue.loop_enabled,
            loop_start: cue.loop_start,
            loop_end: cue.loop_end,
        }
    }
}
