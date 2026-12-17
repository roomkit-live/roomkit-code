//! Correlate GPT-Live transcript fragments with output observed at the local speaker.
use roomkit::voice::{VoiceBackend, VoiceFuture, VoiceSession};
use roomkit_realtime::{RealtimeVoiceProvider, TranscriptionRole};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{
    audio::{Caption, Heard},
    provider::Adapter,
};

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

// A bracketed sound can span multiple deltas. Hold only a possible cue;
// an unknown label counts as ordinary speech as soon as it diverges.
#[derive(Default)]
struct SpeechEvidence {
    letters: usize,
    cue: Option<String>,
}

impl SpeechEvidence {
    fn spoken(&mut self, text: &str, done: bool) -> bool {
        for ch in text.chars() {
            if let Some(cue) = &mut self.cue {
                if ch == ']'
                    && roomkit_tui::render::VOCAL_CUES
                        .iter()
                        .any(|v| v.eq_ignore_ascii_case(cue.trim()))
                {
                    self.cue = None;
                    continue;
                }
                cue.push(ch.to_ascii_lowercase());
                if cue.len() <= 32
                    && roomkit_tui::render::VOCAL_CUES
                        .iter()
                        .any(|v| v.starts_with(cue.trim_start()) || *v == cue.trim())
                {
                    continue;
                }
                self.letters += cue.chars().filter(|c| c.is_alphanumeric()).count();
                self.cue = None;
            } else if ch == '[' {
                self.cue = Some(String::new());
            } else {
                self.letters += usize::from(ch.is_alphanumeric());
            }
            if self.letters >= 2 {
                return true;
            }
        }
        if done && let Some(cue) = self.cue.take() {
            self.letters += cue.chars().filter(|c| c.is_alphanumeric()).count();
        }
        self.letters >= 2
    }
}

#[derive(Default)]
struct Segment {
    response: Response,
    has_audio: bool,
    open: bool,
    split: bool,
    last_played: Option<std::time::Instant>,
    // GPT-Live opens user speech on the first transcript delta. Accumulate
    // evidence only in the response that was audible at that boundary.
    barge_in: Option<SpeechEvidence>,
}

impl Segment {
    fn can_interrupt(&self, playing: bool) -> bool {
        (self.open || playing) && self.audible_now()
    }

    fn interrupt(&mut self, playing: bool) -> Option<Response> {
        if !self.can_interrupt(playing) {
            return None;
        }
        let old = self.response.clone();
        *self = Self {
            open: self.open,
            split: true,
            ..Default::default()
        };
        Some(old)
    }

    fn confirm_interruption(&mut self, text: &str, done: bool, playing: bool) -> Option<Response> {
        let evidence = self.barge_in.as_mut()?;
        if done {
            // The final repeats the complete transcript, including its cues.
            *evidence = SpeechEvidence::default();
        }
        if !evidence.spoken(text, done) {
            if done {
                self.barge_in = None;
            }
            return None;
        }
        self.barge_in = None;
        self.interrupt(playing)
    }

    fn audible_now(&self) -> bool {
        self.last_played
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(180))
    }
}

/// One tracker per voice call. The provider can send text without any audio.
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

    pub(super) fn observe_interruptions(
        self: &Arc<Self>,
        provider: &dyn RealtimeVoiceProvider,
        adapter: Adapter,
        transport: Arc<dyn VoiceBackend>,
    ) {
        if adapter == Adapter::GeminiLive && provider.full_duplex() {
            return;
        }
        let output = self.clone();
        let speaker = transport.clone();
        provider.on_speech_start(Arc::new(move |session| {
            let playing = speaker.is_playing(&session);
            let mut current = crate::sync::lock(&output.current);
            let cut = match adapter {
                Adapter::GeminiLive => current.interrupt(playing),
                Adapter::GptLive => {
                    current.barge_in = current.can_interrupt(playing).then(SpeechEvidence::default);
                    None
                }
            };
            drop(current);
            output.report_interruption(cut, &*speaker, &session)
        }));
        if adapter == Adapter::GptLive {
            let output = self.clone();
            provider.on_transcription(Arc::new(move |session, text, role, done| {
                let cut = if role == TranscriptionRole::User {
                    let playing = transport.is_playing(&session);
                    crate::sync::lock(&output.current).confirm_interruption(&text, done, playing)
                } else {
                    None
                };
                output.report_interruption(cut, &*transport, &session)
            }));
            let output = self.clone();
            provider.on_speech_end(Arc::new(move |_| {
                crate::sync::lock(&output.current).barge_in = None;
                Box::pin(async { Ok(()) })
            }));
        }
    }

    fn report_interruption(
        &self,
        cut: Option<Response>,
        speaker: &dyn VoiceBackend,
        session: &VoiceSession,
    ) -> VoiceFuture<'static> {
        let Some(response) = cut else {
            return Box::pin(async { Ok(()) });
        };
        speaker.interrupt(session);
        let events = self.events.clone();
        Box::pin(async move {
            let _ = events
                .send(Heard::Caption(Caption::Interrupted(response)))
                .await;
            Ok(())
        })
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
    fn a_fragmented_cue_counts_only_the_words_around_it() {
        let mut evidence = SpeechEvidence::default();
        for delta in ["[ch", "uckle", " ]", " [sigh]", " O"] {
            assert!(!evidence.spoken(delta, false));
        }
        assert!(evidence.spoken("ui", false));
        assert!(!SpeechEvidence::default().spoken("[chuckle ]", true));
        assert!(SpeechEvidence::default().spoken("[other]", true));
    }

    #[test]
    fn silence_and_speech_are_distinguished_in_pcm16_frames() {
        assert!(!audible(&[0; 480]));
        assert!(audible(&640_i16.to_le_bytes().repeat(240)));
    }

    #[test]
    fn silence_and_a_finished_response_do_not_mark_the_next_turn_as_a_cut() {
        let mut segment = Segment {
            open: true,
            ..Default::default()
        };
        assert!(segment.interrupt(true).is_none());
        segment.last_played = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        assert!(segment.interrupt(true).is_none());
        segment.open = false;
        segment.last_played = Some(std::time::Instant::now());
        assert!(segment.interrupt(false).is_none());
        // The wire may have ended before buffered sound finishes locally.
        assert!(segment.interrupt(true).is_some());
        assert!(segment.interrupt(true).is_none());
    }
}
