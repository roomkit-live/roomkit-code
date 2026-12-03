//! Correlate GPT-Live transcript fragments with output observed at the local speaker.
use roomkit_realtime::RealtimeVoiceProvider;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::audio::{Caption, Heard};

/// Detect PCM16 speech at approximately -60 dB, as the live provider does.
fn audible(pcm: &[u8]) -> bool {
    let (samples, _) = pcm.as_chunks::<2>();
    let energy: u64 = samples
        .iter()
        .map(|v| u64::from(i16::from_le_bytes(*v).unsigned_abs()).pow(2))
        .sum();
    !samples.is_empty() && energy >= samples.len() as u64 * 33 * 33
}

#[derive(Clone, Debug)]
pub(super) struct Response {
    pub id: Uuid,
    played: Arc<AtomicBool>,
}

impl Default for Response {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            played: Arc::default(),
        }
    }
}
impl Response {
    pub fn played(&self) -> bool {
        self.played.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct Segment {
    response: Response,
    has_audio: bool,
    open: bool,
    split: bool,
    last_played: Option<std::time::Instant>,
}

impl Segment {
    fn audible_now(&self) -> bool {
        self.last_played
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(180))
    }
}

/// One tracker per headset call. The provider can send text without any audio.
/// A silent device callback or PCM discarded on interruption is no playback proof.
pub(crate) struct Output {
    current: Mutex<Segment>,
    events: mpsc::Sender<Heard>,
}

impl Output {
    pub(super) fn new(events: mpsc::Sender<Heard>) -> Arc<Self> {
        Arc::new(Self {
            current: Mutex::default(),
            events,
        })
    }
    /// GPT-Live finalizes both speakers independently. After a cut the final
    /// repeats the whole upstream response, including the words before the cut.
    pub(super) fn caption(&self, done: bool) -> Option<Response> {
        let current = crate::sync::lock(&self.current);
        (!done || !current.split).then(|| current.response.clone())
    }

    pub(super) fn interrupt(&self, playing: bool) -> Option<Response> {
        let mut current = crate::sync::lock(&self.current);
        if !(current.open || playing) || !current.audible_now() {
            return None;
        }
        let old = current.response.clone();
        *current = Segment {
            open: current.open,
            split: true,
            ..Default::default()
        };
        Some(old)
    }

    pub(super) fn audible_now(&self) -> bool {
        crate::sync::lock(&self.current).audible_now()
    }
    pub(super) fn subscribe(self: &Arc<Self>, provider: &dyn RealtimeVoiceProvider) {
        let start = self.clone();
        provider.on_response_start(Arc::new(move |_| {
            *crate::sync::lock(&start.current) = Segment {
                open: true,
                ..Default::default()
            };
            Box::pin(async { Ok(()) })
        }));
        let audio = self.clone();
        provider.on_audio(Arc::new(move |_, pcm| {
            if audible(&pcm) {
                crate::sync::lock(&audio.current).has_audio = true;
            }
            Box::pin(async { Ok(()) })
        }));
        let end = self.clone();
        provider.on_response_end(Arc::new(move |_| {
            let id = {
                let mut current = crate::sync::lock(&end.current);
                current.open = false;
                current.response.id
            };
            let events = end.events.clone();
            Box::pin(async move {
                let _ = events.send(Heard::Caption(Caption::End(id))).await;
                Ok(())
            })
        }));
    }
    pub(crate) fn played(&self, pcm: &[u8]) {
        if !audible(pcm) {
            return;
        }
        let mut current = crate::sync::lock(&self.current);
        if !current.has_audio {
            return;
        }
        current.last_played = Some(std::time::Instant::now());
        if current.response.played.swap(true, Ordering::AcqRel) {
            return;
        }
        let response = current.response.clone();
        let tx = self.events.clone();
        tokio::spawn(async move {
            let _ = tx.send(Heard::Caption(Caption::Played(response))).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_and_speech_are_distinguished_in_pcm16_frames() {
        assert!(!audible(&[0; 480]));
        assert!(audible(&640_i16.to_le_bytes().repeat(240)));
    }

    #[test]
    fn silence_and_a_finished_response_do_not_mark_the_next_turn_as_a_cut() {
        let output = Output::new(mpsc::channel(4).0);
        let mut current = crate::sync::lock(&output.current);
        current.open = true;
        drop(current);
        assert!(output.interrupt(true).is_none());
        let mut current = crate::sync::lock(&output.current);
        current.last_played = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        drop(current);
        assert!(output.interrupt(true).is_none());
        let mut current = crate::sync::lock(&output.current);
        current.open = false;
        current.last_played = Some(std::time::Instant::now());
        drop(current);
        assert!(output.interrupt(false).is_none());
        // The wire may have ended before buffered sound finishes locally.
        assert!(output.interrupt(true).is_some());
        assert!(output.interrupt(true).is_none());
    }
}
