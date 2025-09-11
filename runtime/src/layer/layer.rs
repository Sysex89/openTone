use crate::element::Element;

/// Unique identifier for a layer
pub type LayerId = u64;

/// Represents a layer within a cue for organizing related elements
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub elements: Vec<Element>,
    
    // Audio properties
    pub volume: f32,
    pub pan: f32,        // -1.0 (left) to 1.0 (right)
    pub mute: bool,
    pub solo: bool,
    
    // Effects chain (future expansion)
    // pub effects: Vec<Box<dyn Effect>>,
}

impl Layer {
    /// Create a new layer
    pub fn new(id: LayerId, name: String) -> Self {
        Self {
            id,
            name,
            elements: Vec::new(),
            volume: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
        }
    }

    /// Add an element to the layer
    pub fn add_element(&mut self, element: Element) {
        self.elements.push(element);
    }

    /// Remove an element by ID
    pub fn remove_element(&mut self, element_id: u64) -> Option<Element> {
        if let Some(pos) = self.elements.iter().position(|e| e.id == element_id) {
            Some(self.elements.remove(pos))
        } else {
            None
        }
    }

    /// Get an element by ID
    pub fn get_element(&self, element_id: u64) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == element_id)
    }

    /// Get a mutable element by ID
    pub fn get_element_mut(&mut self, element_id: u64) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.id == element_id)
    }

    /// Reset all elements in the layer
    pub fn reset(&mut self) {
        for element in &mut self.elements {
            element.reset();
        }
    }

    /// Seek all elements to a position
    pub fn seek(&mut self, position_samples: u64) {
        for element in &mut self.elements {
            element.reset_to_position(position_samples);
        }
    }

    /// Calculate the total duration of the layer
    pub fn duration_samples(&self) -> u64 {
        self.elements
            .iter()
            .map(|e| e.start_time_samples + e.duration_samples)
            .max()
            .unwrap_or(0)
    }

    /// Check if layer should be audible
    pub fn is_audible(&self, any_solo_active: bool) -> bool {
        if self.mute {
            return false;
        }
        if any_solo_active {
            return self.solo;
        }
        true
    }

    /// Apply pan law to stereo output
    pub fn apply_pan(&self, left: f32, right: f32) -> (f32, f32) {
        // Simple linear pan law
        // TODO: Implement constant power pan law for better results
        let left_gain = if self.pan <= 0.0 {
            1.0
        } else {
            1.0 - self.pan
        };
        
        let right_gain = if self.pan >= 0.0 {
            1.0
        } else {
            1.0 + self.pan  // pan is negative, so this reduces gain
        };
        
        (left * left_gain * self.volume, right * right_gain * self.volume)
    }
}

/// Information about a layer for UI rendering
#[derive(Debug, Clone)]
pub struct LayerInfo {
    pub id: LayerId,
    pub name: String,
    pub elements: Vec<crate::element::ElementInfo>,
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
}

impl From<&Layer> for LayerInfo {
    fn from(layer: &Layer) -> Self {
        Self {
            id: layer.id,
            name: layer.name.clone(),
            elements: Vec::new(), // Elements need to be converted separately
            volume: layer.volume,
            pan: layer.pan,
            mute: layer.mute,
            solo: layer.solo,
        }
    }
}