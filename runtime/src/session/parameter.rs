//! Engine parameters: named values a game sets at run time and conditional rules read
//! (`ExternalParamCmp`). A session may define a parameter, giving it the value it has until
//! set and the range set values are kept in; a parameter without a definition reads 0 until
//! set and takes any value.
//!
//! A definition may also give the parameter a speed: what the music reads then glides
//! towards each value set instead of jumping there.

/// The value a parameter has until set, the range set values are kept in, and how fast the
/// value the music reads follows a set value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterDef {
    pub default: f32,
    pub min: f32,
    pub max: f32,
    /// How fast the value rises towards a higher value set, in parameter units per second
    /// (0: at once).
    pub rise: f32,
    /// How fast the value falls towards a lower value set, in parameter units per second
    /// (0: at once).
    pub fall: f32,
}

impl ParameterDef {
    /// A definition with `min` no greater than `max` (they are swapped otherwise) and the
    /// default inside the range, followed at once. Values that are not finite count as 0.
    pub fn new(default: f32, min: f32, max: f32) -> Self {
        let (min, max) = (finite(min), finite(max));
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        Self {
            default: finite(default).clamp(min, max),
            min,
            max,
            rise: 0.0,
            fall: 0.0,
        }
    }

    /// The same definition followed at these speeds, in units per second (0, or anything
    /// not a positive finite number: at once).
    pub fn with_speed(self, rise: f32, fall: f32) -> Self {
        let speed = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        Self {
            rise: speed(rise),
            fall: speed(fall),
            ..self
        }
    }

    /// Whether the value the music reads glides in either direction.
    pub fn glides(&self) -> bool {
        self.rise > 0.0 || self.fall > 0.0
    }

    /// `value` brought into the range.
    pub fn clamp(&self, value: f32) -> f32 {
        if value.is_nan() {
            self.default
        } else {
            value.clamp(self.min, self.max)
        }
    }
}

impl Default for ParameterDef {
    /// 0, in the range 0 to 1.
    fn default() -> Self {
        Self::new(0.0, 0.0, 1.0)
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// What the editor shows of a parameter. See [`crate::SessionInfo::parameters`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterInfo {
    pub name: String,
    /// The value set, kept in the range, or else the default. While the parameter glides
    /// (see [`ParameterDef::rise`]) the music reads a value on its way here; see
    /// `AudioEngineHandle::parameter_now`.
    pub value: f32,
    /// Whether a value was set (and not reset since); if not, `value` is the default.
    pub is_set: bool,
    /// The session's definition, if it has one.
    pub definition: Option<ParameterDef>,
    /// Whether anything in the session reads the parameter: a conditional rule, or a track
    /// whose volume follows it.
    pub is_read: bool,
    /// Labelled values a game may set it to by name.
    pub labels: Vec<(String, f32)>,
}

/// The value rules read for a parameter with definition `definition` and set value `set`.
pub(crate) fn effective_value(definition: Option<&ParameterDef>, set: Option<f32>) -> f32 {
    match (definition, set) {
        (Some(def), Some(value)) => def.clamp(value),
        (Some(def), None) => def.default,
        (None, value) => value.unwrap_or(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_orders_the_range_and_keeps_the_default_inside() {
        assert_eq!(
            ParameterDef::new(5.0, 1.0, -1.0),
            ParameterDef {
                default: 1.0,
                min: -1.0,
                max: 1.0,
                rise: 0.0,
                fall: 0.0,
            }
        );
        let def = ParameterDef::new(f32::NAN, f32::NEG_INFINITY, 2.0);
        assert_eq!((def.default, def.min, def.max), (0.0, 0.0, 2.0));
        assert_eq!(def.clamp(3.0), 2.0);
        assert_eq!(def.clamp(f32::NAN), 0.0);
    }

    #[test]
    fn speeds_are_positive_or_zero() {
        let def = ParameterDef::default().with_speed(2.0, -1.0);
        assert_eq!((def.rise, def.fall), (2.0, 0.0));
        assert!(def.glides());
        let def = def.with_speed(f32::INFINITY, f32::NAN);
        assert_eq!((def.rise, def.fall), (0.0, 0.0));
        assert!(!def.glides());
    }

    #[test]
    fn effective_value_prefers_the_set_value_in_range() {
        let def = ParameterDef::new(0.25, 0.0, 1.0);
        assert_eq!(effective_value(Some(&def), None), 0.25);
        assert_eq!(effective_value(Some(&def), Some(4.0)), 1.0);
        assert_eq!(effective_value(None, None), 0.0);
        assert_eq!(effective_value(None, Some(4.0)), 4.0);
    }
}
