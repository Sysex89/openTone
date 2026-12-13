use crate::element::Element;
use crate::layer::{Effect, VolumeCurve};

/// Unique identifier for a layer
pub type LayerId = u64;

/// `volume` as a gain to mix with: not below silence, and `fallback` for one that is not a
/// finite number (gliding to an infinite gain and back would leave the mix not a number).
pub fn volume_or(volume: f32, fallback: f32) -> f32 {
    if volume.is_finite() {
        volume.max(0.0)
    } else {
        fallback
    }
}

/// Represents a layer within a cue for organizing related elements
#[derive(Clone, Debug)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub elements: Vec<Element>,

    // Audio properties
    pub volume: f32,
    pub pan: f32, // -1.0 (left) to 1.0 (right)
    pub mute: bool,
    pub solo: bool,
    /// An engine parameter the volume follows, and how (on top of `volume`).
    pub volume_curve: Option<VolumeCurve>,
    /// Effects, in the order the sound goes through them.
    pub effects: Vec<Effect>,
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
            volume_curve: None,
            effects: Vec::new(),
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

    /// Calculate the total duration of the layer
    pub fn duration_samples(&self) -> u64 {
        self.elements
            .iter()
            .map(|e| e.start_time_samples.saturating_add(e.duration_samples))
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

    /// Left/right output gains from volume and pan. Pan is a balance control: the centre
    /// leaves both sides at full volume and panning turns the opposite side down.
    pub fn gains(&self) -> [f32; 2] {
        let pan = self.pan.clamp(-1.0, 1.0);
        let left = if pan <= 0.0 { 1.0 } else { 1.0 - pan };
        let right = if pan >= 0.0 { 1.0 } else { 1.0 + pan };
        [left * self.volume, right * self.volume]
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
    pub volume_curve: Option<VolumeCurve>,
    pub effects: Vec<Effect>,
}

impl From<&Layer> for LayerInfo {
    fn from(layer: &Layer) -> Self {
        Self {
            id: layer.id,
            name: layer.name.clone(),
            elements: layer.elements.iter().map(|e| e.into()).collect(),
            volume: layer.volume,
            pan: layer.pan,
            mute: layer.mute,
            solo: layer.solo,
            volume_curve: layer.volume_curve.clone(),
            effects: layer.effects.clone(),
        }
    }
}
