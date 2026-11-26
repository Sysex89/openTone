//! A track's volume following an engine parameter along a curve (vertical layering: stems
//! fading in and out as a game's intensity rises and falls).

/// Gain at and below which a curve is silent, in decibels. Silent points count as this
/// level, so a fade from silence moves evenly in decibels like any other.
pub const CURVE_FLOOR_DB: f32 = -80.0;

/// Gain the curve reaches at most, in decibels.
pub const CURVE_MAX_DB: f32 = 12.0;

/// How a track's volume follows an engine parameter: points of (parameter value, gain in
/// decibels), joined evenly in decibels. Below the first point the curve holds the first
/// point's gain, above the last the last's. The track's own volume applies on top.
#[derive(Debug, Clone, PartialEq)]
pub struct VolumeCurve {
    /// Name of the engine parameter followed.
    pub parameter: String,
    /// Sorted by parameter value; never empty. Gains are at most [`CURVE_MAX_DB`]; minus
    /// infinity is silence.
    points: Vec<(f32, f32)>,
}

impl VolumeCurve {
    /// A curve following `parameter` through `points` (parameter value, gain in decibels),
    /// in any order. Points that are not numbers are left out, gains above
    /// [`CURVE_MAX_DB`] are brought down to it, and with no points left the curve is flat
    /// at 0 dB.
    pub fn new(parameter: impl Into<String>, points: impl IntoIterator<Item = (f32, f32)>) -> Self {
        let mut points: Vec<(f32, f32)> = points
            .into_iter()
            .filter(|(x, db)| x.is_finite() && !db.is_nan())
            .map(|(x, db)| (x, db.min(CURVE_MAX_DB)))
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        if points.is_empty() {
            points.push((0.0, 0.0));
        }
        Self {
            parameter: parameter.into(),
            points,
        }
    }

    /// The points, sorted by parameter value.
    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    /// Linear gain at parameter value `x`.
    pub fn gain(&self, x: f32) -> f32 {
        gain_at(&self.points, x)
    }
}

/// Linear gain at `x` on the curve through `points` (sorted, not empty; gains in decibels).
pub(crate) fn gain_at(points: &[(f32, f32)], x: f32) -> f32 {
    let level = |db: f32| db.max(CURVE_FLOOR_DB);
    let db = match points.iter().position(|p| p.0 > x) {
        None => level(points[points.len() - 1].1),
        Some(0) => level(points[0].1),
        Some(i) => {
            let ((x0, d0), (x1, d1)) = (points[i - 1], points[i]);
            let t = (x - x0) / (x1 - x0);
            level(d0) + (level(d1) - level(d0)) * t
        }
    };
    if db <= CURVE_FLOOR_DB {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(gain: f32) -> f32 {
        20.0 * gain.log10()
    }

    #[test]
    fn points_are_joined_evenly_in_decibels() {
        let curve = VolumeCurve::new("x", [(1.0, 0.0), (0.0, -12.0)]);
        assert_eq!(curve.points(), [(0.0, -12.0), (1.0, 0.0)], "sorted");
        assert!((db(curve.gain(0.5)) + 6.0).abs() < 1e-4);
        assert!((db(curve.gain(0.25)) + 9.0).abs() < 1e-4);
    }

    #[test]
    fn the_ends_hold_and_silence_is_silent() {
        let curve = VolumeCurve::new("x", [(0.2, f32::NEG_INFINITY), (0.6, 0.0)]);
        assert_eq!(curve.gain(-5.0), 0.0);
        assert_eq!(curve.gain(0.2), 0.0);
        assert_eq!(curve.gain(9.0), 1.0);
        // Halfway from silence (-80 dB) to 0 dB is -40 dB.
        assert!((db(curve.gain(0.4)) + 40.0).abs() < 1e-3);
    }

    #[test]
    fn odd_points_are_tidied() {
        assert_eq!(VolumeCurve::new("x", []).points(), [(0.0, 0.0)]);
        let curve = VolumeCurve::new("x", [(f32::NAN, 0.0), (0.0, 40.0), (1.0, f32::NAN)]);
        assert_eq!(curve.points(), [(0.0, CURVE_MAX_DB)]);
        // Two points at one value: a step there.
        let step = VolumeCurve::new("x", [(0.5, -20.0), (0.5, 0.0)]);
        assert_eq!(step.gain(0.5), 1.0);
        assert!((db(step.gain(0.49)) + 20.0).abs() < 1e-4);
    }
}
