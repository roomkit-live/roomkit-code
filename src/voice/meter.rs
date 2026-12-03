//! Recent audio levels for the five bars in the terminal.
use std::{sync::Mutex, time::Instant};

const BARS: usize = 5;
pub(super) const FRAME_MS: u64 = 90;
const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub(super) struct Meter {
    start: Instant,
    bins: Mutex<[(u64, u8); BARS]>,
}
impl Default for Meter {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            bins: Mutex::default(),
        }
    }
}
impl Meter {
    fn tick(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX) / FRAME_MS
    }
    pub fn add(&self, level: u8) {
        let tick = self.tick();
        let mut bins = crate::sync::lock(&self.bins);
        let entry = &mut bins[(tick % BARS as u64) as usize];
        *entry = if entry.0 == tick {
            (tick, entry.1.max(level))
        } else {
            (tick, level)
        };
    }
    pub fn bars(&self) -> String {
        let tick = self.tick();
        let bins = crate::sync::lock(&self.bins);
        (0..BARS)
            .rev()
            .map(|age| {
                let level = tick
                    .checked_sub(age as u64)
                    .and_then(|t| {
                        let (when, level) = bins[(t % BARS as u64) as usize];
                        (when == t).then_some(level)
                    })
                    .unwrap_or(0);
                GLYPHS[usize::from(level)]
            })
            .collect()
    }
}
/// Log-spaced RMS thresholds from quiet speech to a loud PCM16 block.
pub(super) fn level(pcm: &[u8]) -> u8 {
    let (samples, _) = pcm.as_chunks::<2>();
    if samples.is_empty() {
        return 0;
    }
    let sum: u64 = samples
        .iter()
        .map(|v| u64::from(i16::from_le_bytes(*v).unsigned_abs()).pow(2))
        .sum();
    let mean = sum / (samples.len() as u64);
    [33_u64, 100, 250, 600, 1400, 3300, 8000]
        .into_iter()
        .filter(|t| mean >= t * t)
        .count() as u8
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meter_tracks_recorded_level_and_holds_the_peak_within_a_frame() {
        let m = Meter::default();
        assert_eq!(m.bars(), "▁▁▁▁▁");
        m.add(level(&640_i16.to_le_bytes().repeat(120)));
        assert!(m.bars().ends_with('▅'));
        m.add(level(&9000_i16.to_le_bytes().repeat(120)));
        m.add(level(&[0; 64]));
        assert!(m.bars().ends_with('█'));
    }
}
