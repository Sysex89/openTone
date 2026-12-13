//! Signal processing for track effects: biquad filters and shelves, a delay line and a
//! reverb. Everything that needs memory gets it when built, off the audio thread; processing
//! allocates nothing.

use std::f32::consts::PI;

/// Coefficients of a biquad (normalised so a0 = 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Coeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coeffs {
    /// Passes everything unchanged.
    pub(crate) const UNITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn normalise(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
        }
    }

    /// The angle and sine-over-2Q terms of the RBJ cookbook, for frequency `hz` at `rate`.
    fn terms(rate: u32, hz: f32, q: f32) -> (f32, f32) {
        let w = 2.0 * PI * (hz / rate.max(1) as f32).clamp(1e-5, 0.49);
        (w, w.sin() / (2.0 * q.max(0.05)))
    }

    pub(crate) fn low_pass(rate: u32, hz: f32, q: f32) -> Self {
        let (w, alpha) = Self::terms(rate, hz, q);
        let c = w.cos();
        Self::normalise(
            [(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub(crate) fn high_pass(rate: u32, hz: f32, q: f32) -> Self {
        let (w, alpha) = Self::terms(rate, hz, q);
        let c = w.cos();
        Self::normalise(
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub(crate) fn peaking(rate: u32, hz: f32, q: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let (w, alpha) = Self::terms(rate, hz, q);
        let c = w.cos();
        Self::normalise(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    /// A shelf (`high` above `hz`, else below), with a gentle slope.
    pub(crate) fn shelf(rate: u32, hz: f32, gain_db: f32, high: bool) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let (w, _) = Self::terms(rate, hz, 1.0);
        let (c, alpha) = (w.cos(), w.sin() / 2.0 * 2f32.sqrt());
        let root = 2.0 * a.sqrt() * alpha;
        if high {
            Self::normalise(
                [
                    a * ((a + 1.0) + (a - 1.0) * c + root),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                    a * ((a + 1.0) + (a - 1.0) * c - root),
                ],
                [
                    (a + 1.0) - (a - 1.0) * c + root,
                    2.0 * ((a - 1.0) - (a + 1.0) * c),
                    (a + 1.0) - (a - 1.0) * c - root,
                ],
            )
        } else {
            Self::normalise(
                [
                    a * ((a + 1.0) - (a - 1.0) * c + root),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                    a * ((a + 1.0) - (a - 1.0) * c - root),
                ],
                [
                    (a + 1.0) + (a - 1.0) * c + root,
                    -2.0 * ((a - 1.0) + (a + 1.0) * c),
                    (a + 1.0) + (a - 1.0) * c - root,
                ],
            )
        }
    }
}

/// A stereo biquad: coefficients and each channel's state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Biquad {
    pub(crate) coeffs: Coeffs,
    z: [[f32; 2]; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            coeffs: Coeffs::UNITY,
            z: [[0.0; 2]; 2],
        }
    }
}

impl Biquad {
    /// Filter interleaved stereo `frames` in place.
    pub(crate) fn process(&mut self, frames: &mut [f32]) {
        let c = self.coeffs;
        for frame in frames.as_chunks_mut::<2>().0 {
            for (x, z) in frame.iter_mut().zip(self.z.iter_mut()) {
                // Transposed direct form II.
                let y = c.b0 * *x + z[0];
                z[0] = c.b1 * *x - c.a1 * y + z[1];
                z[1] = c.b2 * *x - c.a2 * y;
                *x = y;
            }
        }
        // Keep denormals away once the signal has died.
        for z in self.z.iter_mut().flatten() {
            *z = flush(*z);
        }
    }

    /// Forget the signal: silence in, silence out.
    pub(crate) fn clear(&mut self) {
        self.z = [[0.0; 2]; 2];
    }
}

/// `x`, or 0 once it is far below hearing (-400 dB). What a feedback loop keeps dies away
/// towards 0 through subnormal numbers, which some processors work with many times slower
/// than others: enough, in every sample of an effect's tail, to break up the sound.
fn flush(x: f32) -> f32 {
    if x.abs() < 1e-20 { 0.0 } else { x }
}

/// Longest delay a delay effect holds, in seconds.
pub(crate) const MAX_DELAY_SECONDS: f32 = 2.0;

/// A stereo delay line with feedback.
pub(crate) struct DelayLine {
    /// Interleaved stereo, `MAX_DELAY_SECONDS` long.
    buffer: Box<[f32]>,
    /// Next frame to write.
    at: usize,
}

impl DelayLine {
    pub(crate) fn new(rate: u32) -> Self {
        // At least two frames, so there is always a delay of one frame to clamp to.
        let frames = ((MAX_DELAY_SECONDS * rate as f32) as usize + 1).max(2);
        Self {
            buffer: vec![0.0; frames * 2].into(),
            at: 0,
        }
    }

    /// Forget the echoes.
    pub(crate) fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.at = 0;
    }

    /// Echo interleaved stereo `frames` in place: `delay` frames back, fed back by
    /// `feedback`, mixed in by `mix` (0 dry, 1 wet).
    pub(crate) fn process(&mut self, frames: &mut [f32], delay: usize, feedback: f32, mix: f32) {
        let len = self.buffer.len() / 2;
        let delay = delay.clamp(1, len - 1);
        let feedback = feedback.clamp(0.0, 0.95);
        for frame in frames.as_chunks_mut::<2>().0 {
            let read = (self.at + len - delay) % len;
            for ch in 0..2 {
                let wet = self.buffer[read * 2 + ch];
                self.buffer[self.at * 2 + ch] = flush(frame[ch] + wet * feedback);
                frame[ch] = frame[ch] * (1.0 - mix) + wet * mix;
            }
            self.at = (self.at + 1) % len;
        }
    }
}

/// A comb filter with damping in its feedback (Freeverb's).
struct Comb {
    buffer: Box<[f32]>,
    at: usize,
    store: f32,
}

impl Comb {
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buffer[self.at];
        self.store = flush(y * (1.0 - damp) + self.store * damp);
        self.buffer[self.at] = flush(x + self.store * feedback);
        self.at = (self.at + 1) % self.buffer.len();
        y
    }
}

/// An allpass filter (Freeverb's, feedback 0.5).
struct Allpass {
    buffer: Box<[f32]>,
    at: usize,
}

impl Allpass {
    fn process(&mut self, x: f32) -> f32 {
        let delayed = self.buffer[self.at];
        let y = delayed - x;
        self.buffer[self.at] = flush(x + delayed * 0.5);
        self.at = (self.at + 1) % self.buffer.len();
        y
    }
}

/// Comb and allpass lengths of Freeverb, in frames at 44.1 kHz; the right channel's are
/// longer by the stereo spread.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

/// A Freeverb-style stereo reverb.
pub(crate) struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
}

impl Reverb {
    pub(crate) fn new(rate: u32) -> Self {
        let scale = |frames: usize| (frames as f32 * rate as f32 / 44_100.0).max(1.0) as usize;
        let channel = |spread: usize| {
            let combs = COMBS
                .iter()
                .map(|&n| Comb {
                    buffer: vec![0.0; scale(n + spread)].into(),
                    at: 0,
                    store: 0.0,
                })
                .collect();
            let allpasses = ALLPASSES
                .iter()
                .map(|&n| Allpass {
                    buffer: vec![0.0; scale(n + spread)].into(),
                    at: 0,
                })
                .collect();
            (combs, allpasses)
        };
        let (left_combs, left_allpasses) = channel(0);
        let (right_combs, right_allpasses) = channel(SPREAD);
        Self {
            combs: [left_combs, right_combs],
            allpasses: [left_allpasses, right_allpasses],
        }
    }

    /// Forget the tail.
    pub(crate) fn clear(&mut self) {
        for comb in self.combs.iter_mut().flatten() {
            comb.buffer.fill(0.0);
            comb.at = 0;
            comb.store = 0.0;
        }
        for allpass in self.allpasses.iter_mut().flatten() {
            allpass.buffer.fill(0.0);
            allpass.at = 0;
        }
    }

    /// Reverberate interleaved stereo `frames` in place: `size` and `damping` from 0 to 1,
    /// `mix` 0 dry to 1 wet.
    pub(crate) fn process(&mut self, frames: &mut [f32], size: f32, damping: f32, mix: f32) {
        let feedback = size.clamp(0.0, 1.0) * 0.28 + 0.7;
        let damp = damping.clamp(0.0, 1.0) * 0.4;
        let mix = mix.clamp(0.0, 1.0);
        for frame in frames.as_chunks_mut::<2>().0 {
            let input = (frame[0] + frame[1]) * 0.015;
            for ch in 0..2 {
                let mut wet = 0.0;
                for comb in &mut self.combs[ch] {
                    wet += comb.process(input, feedback, damp);
                }
                for allpass in &mut self.allpasses[ch] {
                    wet = allpass.process(wet);
                }
                frame[ch] = frame[ch] * (1.0 - mix) + wet * mix * 3.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Level (RMS, after settling) of a sine at `hz` through `coeffs`.
    fn level(coeffs: Coeffs, hz: f32) -> f32 {
        let rate = 48_000;
        let mut biquad = Biquad {
            coeffs,
            ..Default::default()
        };
        let mut frames: Vec<f32> = (0..rate)
            .flat_map(|i| {
                let s = (2.0 * PI * hz * i as f32 / rate as f32).sin();
                [s, s]
            })
            .collect();
        biquad.process(&mut frames);
        let tail = &frames[frames.len() / 2..];
        (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn a_delay_line_at_no_rate_still_works() {
        let mut line = DelayLine::new(0);
        let mut frames = [1.0, 1.0, 0.0, 0.0];
        line.process(&mut frames, 0, 0.5, 1.0);
        assert_eq!(frames, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn a_butterworth_low_pass_is_3_db_down_at_its_cutoff() {
        let flat = level(Coeffs::UNITY, 1000.0);
        let db = |l: f32| 20.0 * (l / flat).log10();
        let at_cutoff = db(level(
            Coeffs::low_pass(48_000, 1000.0, std::f32::consts::FRAC_1_SQRT_2),
            1000.0,
        ));
        assert!((at_cutoff + 3.0).abs() < 0.3, "{at_cutoff} dB");
        let far_above = db(level(
            Coeffs::low_pass(48_000, 200.0, std::f32::consts::FRAC_1_SQRT_2),
            5000.0,
        ));
        assert!(far_above < -40.0, "{far_above} dB");
        let below = db(level(
            Coeffs::high_pass(48_000, 2000.0, std::f32::consts::FRAC_1_SQRT_2),
            100.0,
        ));
        assert!(below < -40.0, "high pass lets {below} dB through");
    }

    #[test]
    fn shelves_and_peaks_set_their_gain() {
        let flat = level(Coeffs::UNITY, 1000.0);
        let db = |l: f32| 20.0 * (l / flat).log10();
        let low = db(level(Coeffs::shelf(48_000, 200.0, 6.0, false), 30.0));
        assert!((low - 6.0).abs() < 0.5, "low shelf {low}");
        let high = db(level(Coeffs::shelf(48_000, 4000.0, -6.0, true), 15_000.0));
        assert!((high + 6.0).abs() < 0.5, "high shelf {high}");
        let peak = db(level(Coeffs::peaking(48_000, 1000.0, 1.0, 9.0), 1000.0));
        assert!((peak - 9.0).abs() < 0.3, "peak {peak}");
    }

    /// Feed `process` an impulse, then silence a block at a time, and return whether
    /// `state` held a subnormal number (slow to work with, on some processors) after any
    /// block.
    fn holds_subnormals(
        blocks: usize,
        mut process: impl FnMut(&mut [f32]),
        state: impl Fn() -> Vec<f32>,
    ) -> bool {
        let mut block = vec![0.0f32; 1024];
        block[0] = 1.0;
        block[1] = 1.0;
        (0..blocks).any(|_| {
            process(&mut block);
            block.fill(0.0);
            state().iter().any(|x| x.is_subnormal())
        })
    }

    #[test]
    fn a_dying_echo_does_not_pass_through_subnormal_numbers() {
        let line = std::cell::RefCell::new(DelayLine::new(48_000));
        let found = holds_subnormals(
            40,
            |block| line.borrow_mut().process(block, 1, 0.95, 1.0),
            || line.borrow().buffer.to_vec(),
        );
        assert!(!found);
    }

    #[test]
    fn a_dying_reverb_does_not_pass_through_subnormal_numbers() {
        let reverb = std::cell::RefCell::new(Reverb::new(48_000));
        let found = holds_subnormals(
            500,
            |block| reverb.borrow_mut().process(block, 0.0, 0.0, 1.0),
            || {
                let reverb = reverb.borrow();
                let combs = reverb.combs.iter().flatten();
                let allpasses = reverb.allpasses.iter().flatten();
                combs
                    .flat_map(|c| c.buffer.iter().copied().chain([c.store]))
                    .chain(allpasses.flat_map(|a| a.buffer.iter().copied()))
                    .collect()
            },
        );
        assert!(!found);
    }
}
