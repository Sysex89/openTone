use rand::{Rng, SeedableRng};
use rand::rngs::StdRng;
use crate::element::behaviors::{ElementBehavior, PlaybackContext};

/// Randomly selects clips for playback
pub struct RandomBehavior {
    current_index: usize,
    clip_count: usize,
    rng: StdRng,
    seed: u64,
    avoid_repeat: bool,
    last_index: Option<usize>,
}

impl RandomBehavior {
    pub fn new(clip_count: usize, seed: u64) -> Self {
        Self {
            current_index: 0,
            clip_count,
            rng: StdRng::seed_from_u64(seed),
            seed,
            avoid_repeat: true,
            last_index: None,
        }
    }
    
    pub fn set_clip_count(&mut self, count: usize) {
        self.clip_count = count;
    }
    
    pub fn set_avoid_repeat(&mut self, avoid: bool) {
        self.avoid_repeat = avoid;
    }
    
    fn select_random_clip(&mut self) -> usize {
        if self.clip_count == 0 {
            return 0;
        }
        
        if self.clip_count == 1 {
            return 0;
        }
        
        if self.avoid_repeat && self.clip_count > 1 {
            // Avoid repeating the last clip
            let mut index = self.rng.gen_range(0..self.clip_count);
            if let Some(last) = self.last_index {
                if index == last && self.clip_count > 1 {
                    // Pick a different one
                    index = (index + 1 + self.rng.gen_range(0..self.clip_count - 1)) % self.clip_count;
                }
            }
            self.last_index = Some(index);
            index
        } else {
            let index = self.rng.gen_range(0..self.clip_count);
            self.last_index = Some(index);
            index
        }
    }
}

impl ElementBehavior for RandomBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        if self.clip_count == 0 || !context.is_within_bounds() {
            return Vec::new();
        }
        
        // Check if we've advanced to a new loop
        let current_loop = context.current_loop();
        if current_loop > context.loop_count {
            self.on_loop();
        }
        
        vec![self.current_index]
    }
    
    fn on_loop(&mut self) {
        self.current_index = self.select_random_clip();
    }
    
    fn reset(&mut self) {
        // Reset RNG with same seed for reproducibility
        self.rng = StdRng::seed_from_u64(self.seed);
        self.last_index = None;
        self.current_index = self.select_random_clip();
    }
    
    fn name(&self) -> &'static str {
        "Random"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            current_index: self.current_index,
            clip_count: self.clip_count,
            rng: StdRng::seed_from_u64(self.seed),
            seed: self.seed,
            avoid_repeat: self.avoid_repeat,
            last_index: self.last_index,
        })
    }
}

/// Weighted random selection
pub struct WeightedRandomBehavior {
    base: RandomBehavior,
    weights: Vec<f32>,
}

impl WeightedRandomBehavior {
    pub fn new(clip_count: usize, seed: u64) -> Self {
        Self {
            base: RandomBehavior::new(clip_count, seed),
            weights: vec![1.0; clip_count],
        }
    }
    
    pub fn set_weight(&mut self, index: usize, weight: f32) {
        if index < self.weights.len() {
            self.weights[index] = weight.max(0.0);
        }
    }
    
    fn select_weighted_clip(&mut self) -> usize {
        if self.weights.is_empty() {
            return 0;
        }
        
        let total_weight: f32 = self.weights.iter().sum();
        if total_weight <= 0.0 {
            return 0;
        }
        
        let mut random_value = self.base.rng.gen_range(0.0..1.0) * total_weight;
        
        for (index, &weight) in self.weights.iter().enumerate() {
            random_value -= weight;
            if random_value <= 0.0 {
                return index;
            }
        }
        
        self.weights.len() - 1
    }
}

impl ElementBehavior for WeightedRandomBehavior {
    fn get_active_clips(&mut self, context: &PlaybackContext) -> Vec<usize> {
        if self.base.clip_count == 0 || !context.is_within_bounds() {
            return Vec::new();
        }
        
        let current_loop = context.current_loop();
        if current_loop > context.loop_count {
            self.on_loop();
        }
        
        vec![self.base.current_index]
    }
    
    fn on_loop(&mut self) {
        self.base.current_index = self.select_weighted_clip();
    }
    
    fn reset(&mut self) {
        self.base.reset();
        self.base.current_index = self.select_weighted_clip();
    }
    
    fn name(&self) -> &'static str {
        "Weighted Random"
    }
    
    fn clone_box(&self) -> Box<dyn ElementBehavior> {
        Box::new(Self {
            base: RandomBehavior {
                current_index: self.base.current_index,
                clip_count: self.base.clip_count,
                rng: StdRng::seed_from_u64(self.base.seed),
                seed: self.base.seed,
                avoid_repeat: self.base.avoid_repeat,
                last_index: self.base.last_index,
            },
            weights: self.weights.clone(),
        })
    }
}