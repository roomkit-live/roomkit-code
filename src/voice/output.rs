//! Correlate GPT-Live transcript fragments with output observed at the local speaker.
use roomkit_realtime::RealtimeVoiceProvider;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

use super::{
    audio::{Caption, Heard},
    meter::{Meter, audible},
};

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
    pub(super) microphone: Meter,
    pub(super) speaker: Meter,
    events: mpsc::Sender<Heard>,
    speaking: watch::Sender<Option<Uuid>>,
}

impl Output {
    pub(super) fn new(
        events: mpsc::Sender<Heard>,
        speaking: watch::Sender<Option<Uuid>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            current: Mutex::default(),
            microphone: Meter::default(),
            speaker: Meter::default(),
            events,
            speaking,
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
        self.speaking.send_replace(None);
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
            start.speaking.send_replace(None);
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
        let mut current = crate::sync::lock(&self.current);
        if !audible(pcm) {
            if current
                .last_played
                .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(180))
            {
                current.last_played = None;
                self.speaking.send_replace(None);
            }
            return;
        }
        if !current.has_audio {
            return;
        }
        self.speaker.pulse();
        current.last_played = Some(std::time::Instant::now());
        let id = current.response.id;
        self.speaking.send_if_modified(|state| {
            let changed = *state != Some(id);
            *state = Some(id);
            changed
        });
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
    fn silence_and_a_finished_response_do_not_mark_the_next_turn_as_a_cut() {
        let output = Output::new(mpsc::channel(4).0, watch::channel(None).0);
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
