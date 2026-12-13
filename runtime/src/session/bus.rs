//! Named mixer buses on a session, plus perceptual slider gain conversion helpers.

use opentone_format::project::model::{DEFAULT_BUS_NAME, DEFAULT_SFX_BUS_NAME};

/// Unique identifier for a mixer bus within a session.
pub type BusId = u64;

/// Maximum number of mixer buses the audio thread holds at once.
pub const MAX_BUSES: usize = 16;

/// Default bus name for music cues.
pub const DEFAULT_MUSIC_BUS: &str = DEFAULT_BUS_NAME;

/// Default bus name for sound-effects cues.
pub const DEFAULT_SFX_BUS: &str = DEFAULT_SFX_BUS_NAME;

/// A named mixer bus through which cues route on the audio thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Bus {
    pub id: BusId,
    pub name: String,
    /// Linear authoring gain (`>= 0.0`, default `1.0`).
    pub volume: f32,
    pub mute: bool,
    /// Whether this bus dips when the game calls `duck()`.
    pub ducks: bool,
}

impl Bus {
    pub fn new(id: BusId, name: String, ducks: bool) -> Self {
        Self {
            id,
            name,
            volume: 1.0,
            mute: false,
            ducks,
        }
    }

    /// Effective linear gain before any runtime game override (`0.0` when muted).
    pub fn effective_volume(&self) -> f32 {
        if self.mute {
            0.0
        } else if self.volume.is_finite() {
            self.volume.max(0.0)
        } else {
            1.0
        }
    }
}

/// Default buses seeded on every new session: `"Music"` (ducks) and `"SFX"` (does not duck).
pub fn default_buses() -> Vec<Bus> {
    vec![
        Bus::new(0, DEFAULT_MUSIC_BUS.to_string(), true),
        Bus::new(1, DEFAULT_SFX_BUS.to_string(), false),
    ]
}

/// Convert a perceptual slider value in `0.0..=1.0` to a linear amplitude gain (`0.0..=1.0`).
///
/// Uses a quadratic (`x²`) taper matching perceptual volume sliders: `0.0` is silent,
/// `0.5` is `-12 dB` (`0.25`), and `1.0` is unity (`1.0`).
pub fn perceptual_to_linear(slider: f32) -> f32 {
    let s = if slider.is_finite() {
        slider.clamp(0.0, 1.0)
    } else {
        0.0
    };
    s * s
}

/// Inverse of [`perceptual_to_linear`]: convert a linear gain in `0.0..=1.0` back to a
/// `0.0..=1.0` slider position.
pub fn linear_to_perceptual(gain: f32) -> f32 {
    let g = if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    };
    g.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perceptual_gain_conversion_roundtrips_and_clamps() {
        assert_eq!(perceptual_to_linear(0.0), 0.0);
        assert_eq!(perceptual_to_linear(1.0), 1.0);
        assert!((perceptual_to_linear(0.5) - 0.25).abs() < 1e-6);
        assert_eq!(perceptual_to_linear(-0.5), 0.0);
        assert_eq!(perceptual_to_linear(2.0), 1.0);
        assert_eq!(perceptual_to_linear(f32::NAN), 0.0);
        for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let back = linear_to_perceptual(perceptual_to_linear(v));
            assert!((back - v).abs() < 1e-6);
        }
    }
}
