//! Waveform overviews of the audio in clips, for drawing inside them.
//!
//! [`Peaks`] summarises a sound as the lowest and highest sample of each block of frames,
//! at several block sizes, so that drawing a pixel column needs a handful of lookups at any
//! zoom. [`Waveforms`] computes them on background threads, once per audio file.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};

use opentone_runtime::AudioData;

/// Frames per entry at the finest level.
pub const BASE_BLOCK: usize = 64;
/// Each level's blocks are this many times longer than the previous level's.
const LEVEL_FACTOR: usize = 4;

/// The lowest and highest sample of each block of a sound (both channels together), at
/// block sizes of 64, 256, 1024, ... frames.
pub struct Peaks {
    /// `levels[l][i]` covers frames `i * block(l) .. (i + 1) * block(l)`.
    levels: Vec<Vec<(f32, f32)>>,
    frames: usize,
}

impl std::fmt::Debug for Peaks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Peaks")
            .field("frames", &self.frames)
            .field("levels", &self.levels.len())
            .finish()
    }
}

impl Peaks {
    pub fn from_audio(audio: &AudioData) -> Self {
        let frames = audio.frames();
        let channels: Vec<&[f32]> = (0..audio.channel_count())
            .map(|c| audio.output_channel(c))
            .collect();
        let finest: Vec<(f32, f32)> = (0..frames.div_ceil(BASE_BLOCK))
            .map(|i| {
                let range = i * BASE_BLOCK..((i + 1) * BASE_BLOCK).min(frames);
                channels
                    .iter()
                    .flat_map(|c| c[range.clone()].iter())
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &s| {
                        (lo.min(s), hi.max(s))
                    })
            })
            .collect();
        let mut levels = vec![finest];
        while levels.last().is_some_and(|l| l.len() > 1) {
            let coarser = levels
                .last()
                .unwrap()
                .chunks(LEVEL_FACTOR)
                .map(|c| c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), merge))
                .collect();
            levels.push(coarser);
        }
        Self { levels, frames }
    }

    /// Length of the sound in frames.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Lowest and highest sample of frames `start..end`, widened to the 64-frame blocks
    /// they touch (so never narrower than the true range). `None` for an empty range or one
    /// past the end of the sound.
    pub fn range(&self, start: usize, end: usize) -> Option<(f32, f32)> {
        let end = end.min(self.frames);
        if start >= end {
            return None;
        }
        // Blocks a..b of the current level are still to be covered. At each level take the
        // blocks at either end that do not make up a whole block of the next level, then go
        // up a level: a few lookups per level, and exactly the finest blocks of the range.
        let (mut a, mut b) = (start / BASE_BLOCK, end.div_ceil(BASE_BLOCK));
        let mut found = (f32::INFINITY, f32::NEG_INFINITY);
        for entries in &self.levels {
            if a >= b {
                break;
            }
            let head_end = a.next_multiple_of(LEVEL_FACTOR).min(b);
            let tail_start = (b / LEVEL_FACTOR * LEVEL_FACTOR).max(head_end);
            found = entries[a..head_end].iter().fold(found, merge);
            found = entries[tail_start..b].iter().fold(found, merge);
            a = head_end / LEVEL_FACTOR;
            b = tail_start / LEVEL_FACTOR;
        }
        Some(found)
    }
}

fn merge((lo, hi): (f32, f32), &(l, h): &(f32, f32)) -> (f32, f32) {
    (lo.min(l), hi.max(h))
}

/// Waveform overviews by audio file, computed in the background as clips need them.
///
/// Each is kept with the audio it was computed from: audio loaded afresh (the file changed
/// on disk and was reloaded, another project opened) gets a new overview, and one whose
/// audio nothing holds any more is let go.
#[derive(Debug)]
pub struct Waveforms {
    ready: HashMap<String, (Weak<AudioData>, Arc<Peaks>)>,
    pending: HashMap<String, Weak<AudioData>>,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
}

/// A finished overview: the file, the audio it was computed from, and the overview.
type Done = (String, Weak<AudioData>, Peaks);

impl Default for Waveforms {
    fn default() -> Self {
        let (done_tx, done_rx) = channel();
        Self {
            ready: HashMap::new(),
            pending: HashMap::new(),
            done_tx,
            done_rx,
        }
    }
}

impl Waveforms {
    /// The overview of an audio file, once it has been computed.
    pub fn get(&self, asset_id: &str) -> Option<&Arc<Peaks>> {
        self.ready.get(asset_id).map(|(_, peaks)| peaks)
    }

    /// Take in finished overviews, and start computing one for each audio file in `clips`
    /// (asset ID and audio) that has none of that audio yet.
    pub fn update<'a>(&mut self, clips: impl IntoIterator<Item = (&'a str, &'a Arc<AudioData>)>) {
        while let Ok((asset_id, audio, peaks)) = self.done_rx.try_recv() {
            // Only the one still wanted: the audio may have been loaded afresh meanwhile.
            if self
                .pending
                .get(&asset_id)
                .is_some_and(|wanted| wanted.ptr_eq(&audio))
            {
                self.pending.remove(&asset_id);
                self.ready.insert(asset_id, (audio, Arc::new(peaks)));
            }
        }
        self.ready.retain(|_, (audio, _)| audio.strong_count() > 0);
        self.pending.retain(|_, audio| audio.strong_count() > 0);
        for (asset_id, audio) in clips {
            let of_this = |held: &Weak<AudioData>| held.as_ptr() == Arc::as_ptr(audio);
            if self.ready.get(asset_id).is_some_and(|(a, _)| of_this(a))
                || self.pending.get(asset_id).is_some_and(of_this)
            {
                continue;
            }
            let (key, audio, done) = (asset_id.to_string(), audio.clone(), self.done_tx.clone());
            let weak = Arc::downgrade(&audio);
            let spawned = std::thread::Builder::new()
                .name("waveform".into())
                .spawn(move || {
                    let peaks = Peaks::from_audio(&audio);
                    let _ = done.send((key, Arc::downgrade(&audio), peaks));
                });
            match spawned {
                Ok(_) => {
                    self.pending.insert(asset_id.to_string(), weak);
                }
                // No thread to spare: try again next frame.
                Err(_) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(channels: Vec<Vec<f32>>) -> AudioData {
        AudioData::new("t", "/t.wav", 48_000, channels).unwrap()
    }

    /// Exact min/max of frames `start..end` over all channels.
    fn brute(channels: &[Vec<f32>], start: usize, end: usize) -> (f32, f32) {
        channels
            .iter()
            .flat_map(|c| c[start..end].iter())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &s| {
                (lo.min(s), hi.max(s))
            })
    }

    #[test]
    fn block_aligned_ranges_are_exact_at_every_level() {
        // A wobbling signal on the left, a different one on the right; 100 000 frames.
        let left: Vec<f32> = (0..100_000)
            .map(|i| ((i as f32) * 0.013).sin() * 0.8)
            .collect();
        let right: Vec<f32> = (0..100_000)
            .map(|i| ((i as f32) * 0.0021).cos() * (i as f32 / 100_000.0))
            .collect();
        let channels = vec![left, right];
        let peaks = Peaks::from_audio(&audio(channels.clone()));
        assert_eq!(peaks.frames(), 100_000);
        for (start, end) in [
            (0, 64),
            (64, 128),
            (0, 100_000),
            (1_024, 5_120),
            (65_536, 98_304),
            (99_968, 100_000), // the short last block
        ] {
            assert_eq!(peaks.range(start, end), Some(brute(&channels, start, end)));
        }
    }

    #[test]
    fn every_block_aligned_range_is_exact() {
        // 70 blocks: levels of 70, 18, 5, 2 and 1 entries, with ragged ends.
        let frames = 70 * BASE_BLOCK - 13;
        let channels = vec![
            (0..frames)
                .map(|i| ((i * 7919 % 1013) as f32 / 1013.0) - 0.5)
                .collect::<Vec<f32>>(),
        ];
        let peaks = Peaks::from_audio(&audio(channels.clone()));
        for a in 0..70 {
            for b in a + 1..=70 {
                let (start, end) = (a * BASE_BLOCK, (b * BASE_BLOCK).min(frames));
                assert_eq!(
                    peaks.range(start, end),
                    Some(brute(&channels, start, end)),
                    "blocks {a}..{b}"
                );
            }
        }
    }

    #[test]
    fn unaligned_ranges_contain_the_true_range() {
        let left: Vec<f32> = (0..20_000).map(|i| ((i as f32) * 0.07).sin()).collect();
        let channels = vec![left];
        let peaks = Peaks::from_audio(&audio(channels.clone()));
        for (start, end) in [(10, 11), (100, 9_999), (3, 19_997), (12_345, 12_400)] {
            let (lo, hi) = peaks.range(start, end).unwrap();
            let (true_lo, true_hi) = brute(&channels, start, end);
            assert!(lo <= true_lo && hi >= true_hi, "{start}..{end}");
            // Never wider than the blocks around the range.
            let (s, e) = (start / 64 * 64, end.div_ceil(64) * 64);
            let (block_lo, block_hi) = brute(&channels, s, e.min(20_000));
            assert!(lo >= block_lo && hi <= block_hi, "{start}..{end}");
        }
        assert_eq!(peaks.range(5, 5), None);
        assert_eq!(peaks.range(20_000, 20_100), None);
    }

    #[test]
    fn overviews_are_computed_in_the_background_once() {
        let mut waveforms = Waveforms::default();
        let sound = Arc::new(audio(vec![vec![0.25, -0.5, 0.75]]));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while waveforms.get("/t.wav").is_none() {
            assert!(std::time::Instant::now() < deadline);
            waveforms.update([("/t.wav", &sound)]);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            waveforms.get("/t.wav").unwrap().range(0, 3),
            Some((-0.5, 0.75))
        );
        assert!(waveforms.pending.is_empty());

        // The file changed on disk and was loaded again: a new overview.
        let reloaded = Arc::new(audio(vec![vec![0.1, 0.2]]));
        while waveforms.get("/t.wav").unwrap().frames() != 2 {
            assert!(std::time::Instant::now() < deadline);
            waveforms.update([("/t.wav", &reloaded)]);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Once nothing holds the audio, its overview goes.
        drop((sound, reloaded));
        waveforms.update([]);
        assert!(waveforms.get("/t.wav").is_none());
    }
}
