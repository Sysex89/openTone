//! Effects on a track: filters, EQ, delay and reverb, each setting optionally following an
//! engine parameter (a cave's reverb, an underwater low-pass).

use opentone_format::project::model as file;

/// What an effect does, and its settings.
#[derive(Debug, Clone, PartialEq)]
pub enum EffectKind {
    LowPass {
        cutoff_hz: f32,
        q: f32,
    },
    HighPass {
        cutoff_hz: f32,
        q: f32,
    },
    /// A low shelf at 200 Hz, a peak at `mid_hz` and a high shelf at 4 kHz.
    Eq3 {
        low_db: f32,
        mid_db: f32,
        mid_hz: f32,
        high_db: f32,
    },
    Delay {
        time_ms: f32,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        size: f32,
        damping: f32,
        mix: f32,
    },
}

impl EffectKind {
    /// Every kind, with settings to start from.
    pub fn all() -> [EffectKind; 5] {
        [
            EffectKind::LowPass {
                cutoff_hz: 2000.0,
                q: 0.707,
            },
            EffectKind::HighPass {
                cutoff_hz: 200.0,
                q: 0.707,
            },
            EffectKind::Eq3 {
                low_db: 0.0,
                mid_db: 0.0,
                mid_hz: 1000.0,
                high_db: 0.0,
            },
            EffectKind::Delay {
                time_ms: 375.0,
                feedback: 0.35,
                mix: 0.3,
            },
            EffectKind::Reverb {
                size: 0.6,
                damping: 0.5,
                mix: 0.3,
            },
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            EffectKind::LowPass { .. } => "Low-pass",
            EffectKind::HighPass { .. } => "High-pass",
            EffectKind::Eq3 { .. } => "EQ",
            EffectKind::Delay { .. } => "Delay",
            EffectKind::Reverb { .. } => "Reverb",
        }
    }

    /// The names of its settings, in order.
    pub fn setting_names(&self) -> &'static [&'static str] {
        match self {
            EffectKind::LowPass { .. } | EffectKind::HighPass { .. } => &["cutoff_hz", "q"],
            EffectKind::Eq3 { .. } => &["low_db", "mid_db", "mid_hz", "high_db"],
            EffectKind::Delay { .. } => &["time_ms", "feedback", "mix"],
            EffectKind::Reverb { .. } => &["size", "damping", "mix"],
        }
    }

    /// Its settings, in the order of [`Self::setting_names`].
    pub fn values(&self) -> [f32; 4] {
        match *self {
            EffectKind::LowPass { cutoff_hz, q } | EffectKind::HighPass { cutoff_hz, q } => {
                [cutoff_hz, q, 0.0, 0.0]
            }
            EffectKind::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            } => [low_db, mid_db, mid_hz, high_db],
            EffectKind::Delay {
                time_ms,
                feedback,
                mix,
            } => [time_ms, feedback, mix, 0.0],
            EffectKind::Reverb { size, damping, mix } => [size, damping, mix, 0.0],
        }
    }

    /// The same kind with settings `v`, kept in their ranges.
    pub fn with_values(&self, v: [f32; 4]) -> Self {
        let hz = |f: f32| f.clamp(20.0, 20_000.0);
        let unit = |f: f32| f.clamp(0.0, 1.0);
        match self {
            EffectKind::LowPass { .. } => EffectKind::LowPass {
                cutoff_hz: hz(v[0]),
                q: v[1].clamp(0.1, 20.0),
            },
            EffectKind::HighPass { .. } => EffectKind::HighPass {
                cutoff_hz: hz(v[0]),
                q: v[1].clamp(0.1, 20.0),
            },
            EffectKind::Eq3 { .. } => EffectKind::Eq3 {
                low_db: v[0].clamp(-24.0, 24.0),
                mid_db: v[1].clamp(-24.0, 24.0),
                mid_hz: hz(v[2]),
                high_db: v[3].clamp(-24.0, 24.0),
            },
            EffectKind::Delay { .. } => EffectKind::Delay {
                time_ms: v[0].clamp(1.0, 2000.0),
                feedback: v[1].clamp(0.0, 0.95),
                mix: unit(v[2]),
            },
            EffectKind::Reverb { .. } => EffectKind::Reverb {
                size: unit(v[0]),
                damping: unit(v[1]),
                mix: unit(v[2]),
            },
        }
    }

    /// Whether two effects are of the same kind (whatever their settings).
    pub fn same_kind(&self, other: &EffectKind) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// A setting following an engine parameter: points of (parameter value, setting value),
/// joined linearly, held beyond the ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Follow {
    /// One of its effect's [`EffectKind::setting_names`].
    pub setting: String,
    pub parameter: String,
    pub points: Vec<(f32, f32)>,
}

impl Follow {
    /// The setting's value with the parameter at `x`.
    pub fn value(&self, x: f32) -> Option<f32> {
        follow_value(&sorted_points(&self.points), x)
    }
}

/// `points` in order of parameter value, without any that are not numbers.
pub(crate) fn sorted_points(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut sorted: Vec<(f32, f32)> = points
        .iter()
        .copied()
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    sorted
}

/// The value at `x` of the line through `points` (sorted by [`sorted_points`]), held beyond
/// the ends. Allocates nothing: the audio thread calls it.
pub(crate) fn follow_value(points: &[(f32, f32)], x: f32) -> Option<f32> {
    let (first, last) = (*points.first()?, *points.last()?);
    // A parameter that is not a number reads as the low end.
    if x.is_nan() || x <= first.0 {
        return Some(first.1);
    }
    if x >= last.0 {
        return Some(last.1);
    }
    let i = points
        .partition_point(|p| p.0 <= x)
        .clamp(1, points.len() - 1);
    let ((x0, y0), (x1, y1)) = (points[i - 1], points[i]);
    Some(if x1 > x0 {
        y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    } else {
        y1
    })
}

/// An effect on a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub kind: EffectKind,
    pub enabled: bool,
    pub follow: Vec<Follow>,
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        Self {
            kind,
            enabled: true,
            follow: Vec::new(),
        }
    }
}

impl Effect {
    pub fn to_file(&self) -> file::TrackEffect {
        let kind = match self.kind {
            EffectKind::LowPass { cutoff_hz, q } => file::EffectSpec::LowPass { cutoff_hz, q },
            EffectKind::HighPass { cutoff_hz, q } => file::EffectSpec::HighPass { cutoff_hz, q },
            EffectKind::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            } => file::EffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            },
            EffectKind::Delay {
                time_ms,
                feedback,
                mix,
            } => file::EffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            },
            EffectKind::Reverb { size, damping, mix } => {
                file::EffectSpec::Reverb { size, damping, mix }
            }
        };
        file::TrackEffect {
            kind,
            enabled: self.enabled,
            follow: self
                .follow
                .iter()
                .map(|f| file::EffectFollow {
                    setting: f.setting.clone(),
                    parameter: f.parameter.clone(),
                    points: f.points.clone(),
                })
                .collect(),
        }
    }

    /// An effect from a file, its settings kept in their ranges.
    pub fn from_file(effect: &file::TrackEffect) -> Self {
        let kind = match effect.kind {
            file::EffectSpec::LowPass { cutoff_hz, q } => EffectKind::LowPass { cutoff_hz, q },
            file::EffectSpec::HighPass { cutoff_hz, q } => EffectKind::HighPass { cutoff_hz, q },
            file::EffectSpec::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            } => EffectKind::Eq3 {
                low_db,
                mid_db,
                mid_hz,
                high_db,
            },
            file::EffectSpec::Delay {
                time_ms,
                feedback,
                mix,
            } => EffectKind::Delay {
                time_ms,
                feedback,
                mix,
            },
            file::EffectSpec::Reverb { size, damping, mix } => {
                EffectKind::Reverb { size, damping, mix }
            }
        };
        let kind = kind.with_values(kind.values().map(|v| if v.is_finite() { v } else { 0.0 }));
        Self {
            kind,
            enabled: effect.enabled,
            follow: effect
                .follow
                .iter()
                .map(|f| Follow {
                    setting: f.setting.clone(),
                    parameter: f.parameter.clone(),
                    points: f.points.clone(),
                })
                .collect(),
        }
    }
}
