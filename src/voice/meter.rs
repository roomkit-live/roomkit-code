//! A two-cell dotted square for the terminal's microphone and speaker.
use std::{sync::Mutex, time::Instant};

pub(super) const FRAME_MS: u64 = 400;
// Two Braille cells form a four-by-four square. Only one interior dot moves.
const OUTLINE: &str = "⣏⣹";
const ACTIVE: [&str; 4] = ["⣟⣹", "⣏⣻", "⣏⣽", "⣯⣹"];

pub(super) struct Meter {
    start: Instant,
    last_sound: Mutex<Option<u64>>,
}
impl Default for Meter {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            last_sound: Mutex::default(),
        }
    }
}
impl Meter {
    fn tick(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX) / FRAME_MS
    }
    pub fn pulse(&self) {
        *crate::sync::lock(&self.last_sound) = Some(self.tick());
    }
    pub fn icon(&self) -> &'static str {
        self.icon_at(self.tick())
    }
    fn icon_at(&self, tick: u64) -> &'static str {
        if crate::sync::lock(&self.last_sound).is_some_and(|t| tick.saturating_sub(t) <= 1) {
            ACTIVE[(tick % 4) as usize]
        } else {
            OUTLINE
        }
    }
}

/// Detect PCM16 speech at approximately -60 dB, as the live provider does.
pub(super) fn audible(pcm: &[u8]) -> bool {
    let (samples, _) = pcm.as_chunks::<2>();
    let energy: u64 = samples
        .iter()
        .map(|v| u64::from(i16::from_le_bytes(*v).unsigned_abs()).pow(2))
        .sum();
    !samples.is_empty() && energy >= samples.len() as u64 * 33 * 33
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_moves_one_interior_dot_and_silence_restores_the_outline() {
        let m = Meter::default();
        assert_eq!(m.icon_at(0), OUTLINE);
        for tick in 0..4 {
            *crate::sync::lock(&m.last_sound) = Some(tick);
            let icon = m.icon_at(tick);
            let extra: u32 = icon
                .chars()
                .zip(OUTLINE.chars())
                .map(|(dot, border)| {
                    assert_eq!(dot as u32 & border as u32, border as u32);
                    (dot as u32 ^ border as u32).count_ones()
                })
                .sum();
            assert_eq!(extra, 1);
            assert_ne!(icon, m.icon_at(tick + 1));
        }
        assert_eq!(m.icon_at(5), OUTLINE);
        assert!(!audible(&[0; 480]));
        assert!(audible(&640_i16.to_le_bytes().repeat(240)));
    }
}
