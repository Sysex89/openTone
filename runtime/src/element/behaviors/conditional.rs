use crate::element::behaviors::{ElementBehavior, PlaybackContext};

/// Condition for selecting a clip
#[derive(Clone, Debug)]
pub enum ClipCondition {
    /// Always select this clip
    Always,
    /// Select based on parameter range
    Parameter {
        name: String,
        min: f32,
        max: f32,
    },
    /// Select based on game state
    State {
        name: String,
        value: String,
    },
    /// Combine conditions with AND
    All(Vec<ClipCondition>),
    /// Combine conditions with OR
    Any(Vec<ClipCondition>),
}

impl ClipCondition {
    pub fn evaluate(&self, context: &PlaybackContext) -> bool {
        match self {
            ClipCondition::Always => true,
            ClipCondition::Parameter { name, min, max } => {
                if let Some(&value) = context.game_parameters.get(name) {
                    value >= *min && value <= *max
                } else {
                    false
                }
            }
            ClipCondition::State { name, value } => {
                context.game_states.get(name) == Some(value)
            }
            ClipCondition::All(conditions) => {
                conditions.iter().all(|c| c.evaluate(context))
            }
            ClipCondition::Any(conditions) => {
                conditions.iter().any(|c| c.evaluate(context))
            }
        }
    }
}

/// Plays clips based on conditions
pub struct ConditionalBehavior {
    conditions: Vec<ClipCondition>,
    fallback_index: Option<usize>,
}

impl ConditionalBehavior {
    pub fn new() -> Self {
        Self {
            conditions: Vec::new(),
            fallback_index: Some(0),
        }
    }
    
    pub fn set_condition(&mut self, index: usize, condition: ClipCondition) {
        while self.conditions.len() <= index {
            self.conditions.push(ClipCondition::Always);
        }
        self.conditions[index] = condition;
    }
    
    pub fn set_fallback(&mut self, index: Option<usize>) {
        self.fallback_index = index;
    }
}

impl ElementBehavior for ConditionalBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        if !context.is_within_bounds() {
            return Vec::new();
        }
        
        // Find all clips whose conditions are met
        let mut active_clips = Vec::new();
        for (index, condition) in self.conditions.iter().enumerate() {
            if condition.evaluate(context) {
                active_clips.push(index);
            }
        }
        
        // If no conditions met, use fallback
        if active_clips.is_empty() {
            if let Some(fallback) = self.fallback_index {
                active_clips.push(fallback);
            }
        }
        
        active_clips
    }
    
    fn on_loop(&mut self) {
        // Conditions don't change on loop
    }
    
    fn reset(&mut self) {
        // Nothing to reset for conditions
    }
    
    fn name(&self) -> &'static str {
        "Conditional"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            conditions: self.conditions.clone(),
            fallback_index: self.fallback_index,
        })
    }
}

/// Example conditions for common game scenarios
impl ClipCondition {
    /// Health-based condition
    pub fn health_range(min: f32, max: f32) -> Self {
        ClipCondition::Parameter {
            name: "health".to_string(),
            min,
            max,
        }
    }
    
    /// Speed-based condition
    pub fn speed_range(min: f32, max: f32) -> Self {
        ClipCondition::Parameter {
            name: "speed".to_string(),
            min,
            max,
        }
    }
    
    /// Combat state condition
    pub fn in_combat(is_combat: bool) -> Self {
        ClipCondition::State {
            name: "combat".to_string(),
            value: if is_combat { "true" } else { "false" }.to_string(),
        }
    }
    
    /// Day/night condition
    pub fn time_of_day(time: &str) -> Self {
        ClipCondition::State {
            name: "time_of_day".to_string(),
            value: time.to_string(),
        }
    }
}