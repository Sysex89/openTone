//! Engine parameters: named values a game sets at run time and conditional rules read
//! (`ExternalParamCmp`). A session may define a parameter, giving it the value it has until
//! set and the range set values are kept in; a parameter without a definition reads 0 until
//! set and takes any value.

/// The value a parameter has until set, and the range set values are kept in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterDef {
    pub default: f32,
    pub min: f32,
    pub max: f32,
}

impl ParameterDef {
    /// A definition with `min` no greater than `max` (they are swapped otherwise) and the
    /// default inside the range. Values that are not finite count as 0.
    pub fn new(default: f32, min: f32, max: f32) -> Self {
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let (min, max) = (finite(min), finite(max));
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        Self {
            default: finite(default).clamp(min, max),
            min,
            max,
        }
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

/// What the editor shows of a parameter. See [`crate::SessionInfo::parameters`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterInfo {
    pub name: String,
    /// The value rules read: the one set, kept in the range, or else the default.
    pub value: f32,
    /// Whether a value was set (and not reset since); if not, `value` is the default.
    pub is_set: bool,
    /// The session's definition, if it has one.
    pub definition: Option<ParameterDef>,
    /// Whether any conditional rule in the session reads the parameter.
    pub read_by_rules: bool,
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
                max: 1.0
            }
        );
        let def = ParameterDef::new(f32::NAN, f32::NEG_INFINITY, 2.0);
        assert_eq!((def.default, def.min, def.max), (0.0, 0.0, 2.0));
        assert_eq!(def.clamp(3.0), 2.0);
        assert_eq!(def.clamp(f32::NAN), 0.0);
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
