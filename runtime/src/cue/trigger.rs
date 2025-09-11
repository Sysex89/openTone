use std::time::Duration;

/// Parameters for triggering a cue
#[derive(Debug, Clone)]
pub struct TriggerParameters {
    pub volume_range: (f32, f32),
    pub pitch_range: (f32, f32),
    pub start_delay: Option<Duration>,
    pub loop_settings: LoopSettings,
    pub fade_in_ms: Option<u32>,
    pub fade_out_ms: Option<u32>,
}

impl Default for TriggerParameters {
    fn default() -> Self {
        Self {
            volume_range: (1.0, 1.0),
            pitch_range: (1.0, 1.0),
            start_delay: None,
            loop_settings: LoopSettings::default(),
            fade_in_ms: None,
            fade_out_ms: None,
        }
    }
}

/// Loop settings for a cue
#[derive(Debug, Clone)]
pub struct LoopSettings {
    pub is_looping: bool,
    pub loop_count: Option<u32>, // None = infinite
    pub loop_start_samples: Option<u64>,
    pub loop_end_samples: Option<u64>,
}

impl Default for LoopSettings {
    fn default() -> Self {
        Self {
            is_looping: false,
            loop_count: None,
            loop_start_samples: None,
            loop_end_samples: None,
        }
    }
}

/// A trigger instance for a cue with randomized parameters
pub struct CueTrigger {
    pub cue_id: u64,
    pub volume: f32,
    pub pitch: f32,
    pub delay_samples: u64,
    pub instance_id: u64, // Unique ID for this trigger instance
}

impl CueTrigger {
    /// Create a new trigger from parameters
    pub fn from_params(
        cue_id: u64, 
        params: &TriggerParameters, 
        sample_rate: u32,
        instance_id: u64
    ) -> Self {
        // Randomize volume within range
        let volume = if params.volume_range.0 == params.volume_range.1 {
            params.volume_range.0
        } else {
            let range = params.volume_range.1 - params.volume_range.0;
            params.volume_range.0 + (rand::random::<f32>() * range)
        };

        // Randomize pitch within range
        let pitch = if params.pitch_range.0 == params.pitch_range.1 {
            params.pitch_range.0
        } else {
            let range = params.pitch_range.1 - params.pitch_range.0;
            params.pitch_range.0 + (rand::random::<f32>() * range)
        };

        // Calculate delay in samples
        let delay_samples = params.start_delay
            .map(|d| (d.as_secs_f32() * sample_rate as f32) as u64)
            .unwrap_or(0);

        Self {
            cue_id,
            volume,
            pitch,
            delay_samples,
            instance_id,
        }
    }
}

/// Cue trigger conditions for game integration
#[derive(Debug, Clone)]
pub enum TriggerCondition {
    /// Always trigger
    Always,
    /// Trigger based on a parameter value
    Parameter {
        name: String,
        min_value: f32,
        max_value: f32,
    },
    /// Trigger based on game state
    State {
        state_name: String,
        required_value: String,
    },
    /// Trigger randomly with probability
    Random {
        probability: f32, // 0.0 to 1.0
    },
    /// Multiple conditions (all must be true)
    All(Vec<TriggerCondition>),
    /// Multiple conditions (any must be true)
    Any(Vec<TriggerCondition>),
}

impl TriggerCondition {
    /// Evaluate if the condition is met
    pub fn evaluate(&self, context: &TriggerContext) -> bool {
        match self {
            TriggerCondition::Always => true,
            TriggerCondition::Parameter { name, min_value, max_value } => {
                if let Some(value) = context.parameters.get(name) {
                    *value >= *min_value && *value <= *max_value
                } else {
                    false
                }
            }
            TriggerCondition::State { state_name, required_value } => {
                context.states.get(state_name) == Some(required_value)
            }
            TriggerCondition::Random { probability } => {
                rand::random::<f32>() < *probability
            }
            TriggerCondition::All(conditions) => {
                conditions.iter().all(|c| c.evaluate(context))
            }
            TriggerCondition::Any(conditions) => {
                conditions.iter().any(|c| c.evaluate(context))
            }
        }
    }
}

/// Context for evaluating trigger conditions
pub struct TriggerContext {
    pub parameters: std::collections::HashMap<String, f32>,
    pub states: std::collections::HashMap<String, String>,
}

// Add rand as dependency for random values
use rand;