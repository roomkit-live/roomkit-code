//! One local voice call. Only the room's selected coding agent can operate on the project.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{provider, settings::Settings};
use roomkit::model::{ChannelId, ParticipantId, RoomId};
use roomkit::voice::{VoiceBackend, VoiceSessionState};
use roomkit_providers_client::realtime::InputPreviewCallback;
use roomkit_providers_local_audio::LocalAudioBackend;
use roomkit_realtime::{
    RealtimeVoiceChannel, RealtimeVoiceChannelOptions, RealtimeVoiceProvider, ReasoningBackend,
    ReasoningOutput, ReasoningRequest, ReasoningStream, StartSessionOptions, TranscriptionRole,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::output::{Output, Response};
use crate::Result;

use roomkit_tools_coding_agent::voice::CONSULT;
const WORK_TIMEOUT: Duration = Duration::from_secs(1800);

const PROMPT: &str = "You are the voice of RoomKit Code. Speak briefly in the user's language. \
Handle small talk yourself. Delegate project questions and requests for code or tools to \
the selected coding agent. You may acknowledge a request while it works. Summarize its result in one or two \
spoken sentences. Never read source code, commands, diffs or logs aloud unless asked. \
If interrupted, listen and address the new turn. After a clarification, or when asked to continue, \
pick up the unfinished explanation where it left off if it is still relevant. \
Only report completed work from the agent's result. The user can keep typing in the same chat.";

pub(super) type Answer = watch::Sender<Option<String>>;

pub(super) type Recorded = watch::Sender<Option<std::result::Result<u64, String>>>;

#[derive(Default)]
struct InputPreview {
    words: String,
    // A provider can deliver the partial and final before the UI's next poll.
    // Keep the final visible until this specific utterance is admitted or rejected.
    recorded: Option<Recorded>,
}

impl InputPreview {
    fn observer(drafts: watch::Sender<Self>) -> InputPreviewCallback {
        Arc::new(move |_, words| {
            drafts.send_if_modified(|current| {
                if words.is_empty() && (current.recorded.is_some() || current.words.is_empty()) {
                    return false;
                }
                *current = InputPreview::new(words, None);
                true
            });
        })
    }

    fn new(words: &str, recorded: Option<Recorded>) -> Self {
        let start = words.ceil_char_boundary(words.len().saturating_sub(210));
        Self {
            words: words[start..].to_owned(),
            recorded,
        }
    }
}

pub(super) enum Heard {
    Listening,
    Usage,
    Warning(String),
    User { text: String, recorded: Recorded },
    Delegate(Answer),
    Caption(Caption),
    Ended(String),
}

pub(super) enum Caption {
    Words {
        response: Response,
        text: String,
        done: bool,
        user: Option<Recorded>,
    },
    Played(Response),
    Interrupted(Response),
    End(uuid::Uuid),
}

// GPT-Live can delegate before its silence timer finalizes the utterance. Both
// callbacks share the same answer cell until the next utterance starts.
#[derive(Default)]
struct Utterance {
    words: String,
    job: Arc<Job>,
}

impl Utterance {
    fn finish_empty(&mut self) {
        self.job.finalized.send_replace(true);
        self.job.recorded.send_replace(Some(Err(
            "The voice turn ended without a transcript".into()
        )));
    }
}

#[derive(Default)]
struct Job {
    finalized: watch::Sender<bool>,
    recorded: Recorded,
    answer: Answer,
    started: std::sync::atomic::AtomicBool,
}

struct Dialogue {
    user: Mutex<Utterance>,
    delegations: Mutex<std::collections::HashMap<String, Arc<Job>>>,
    events: mpsc::Sender<Heard>,
}
impl Dialogue {
    async fn delegate(&self, job: &Job) -> Result<String> {
        let mut stored = job.recorded.subscribe();
        let admission = stored
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "Voice disconnected")?
            .clone();
        admission.ok_or("Missing voice transcript")??;
        let mut reply = job.answer.subscribe();
        if !job.started.swap(true, std::sync::atomic::Ordering::AcqRel) {
            self.events
                .send(Heard::Delegate(job.answer.clone()))
                .await
                .map_err(|_| "Voice disconnected")?;
        }
        let result = reply
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "The voice request ended")?;
        Ok(result.clone().unwrap_or_default())
    }

    fn pin(&self, id: String) {
        let job = crate::sync::lock(&self.user).job.clone();
        let mut pending = crate::sync::lock(&self.delegations);
        if pending.len() < 64 {
            pending.insert(id, job);
        }
    }

    fn channel_options(
        self: Arc<Self>,
        adapter: provider::Adapter,
        provider: &dyn RealtimeVoiceProvider,
    ) -> RealtimeVoiceChannelOptions {
        match adapter {
            provider::Adapter::GptLive => RealtimeVoiceChannelOptions {
                reasoning_backend: Some(self),
                reasoning_timeout_s: WORK_TIMEOUT,
                ..Default::default()
            },
            provider::Adapter::GeminiLive => self.gemini_tools(provider),
        }
    }

    fn gemini_tools(
        self: &Arc<Self>,
        provider: &dyn RealtimeVoiceProvider,
    ) -> RealtimeVoiceChannelOptions {
        let dialogue = self.clone();
        provider.on_tool_call(Arc::new(move |_, id, name, _| {
            if name == CONSULT {
                dialogue.pin(id);
            }
            Box::pin(async { Ok(()) })
        }));
        let dialogue = self.clone();
        provider.on_tool_call_cancelled(Arc::new(move |_, ids| {
            let mut pending = crate::sync::lock(&dialogue.delegations);
            for id in ids {
                pending.remove(&id);
            }
            Box::pin(async { Ok(()) })
        }));
        let dialogue = self.clone();
        let handler = roomkit_tools_coding_agent::voice::handler(move |id| {
            let job = id.and_then(|id| crate::sync::lock(&dialogue.delegations).remove(&id));
            let dialogue = dialogue.clone();
            async move {
                let job = job
                    .ok_or_else(|| roomkit_ai::ToolError::refused("No matching spoken request"))?;
                // A tool-only response can arrive without any input transcription.
                // Bound that wait separately from the room’s admission hook and coding work.
                let mut finalized = job.finalized.subscribe();
                tokio::time::timeout(Duration::from_secs(10), finalized.wait_for(|done| *done))
                    .await
                    .map_err(|_| {
                        roomkit_ai::ToolError::refused(
                            "No transcript was received. Ask the user to repeat the request.",
                        )
                    })?
                    .map_err(|_| roomkit_ai::ToolError::refused("Voice disconnected"))?;
                dialogue
                    .delegate(&job)
                    .await
                    .map(Into::into)
                    .map_err(|e| roomkit_ai::ToolError::refused(e.to_string()))
            }
        });
        RealtimeVoiceChannelOptions {
            tools: Some(vec![roomkit_tools_coding_agent::voice::definition()]),
            tool_handler: Some(handler),
            tool_concurrency: [(CONSULT.to_owned(), roomkit_ai::ToolConcurrency::Sequential)]
                .into(),
            tool_timeout_seconds: Some(WORK_TIMEOUT),
            ..Default::default()
        }
    }

    fn speech(
        self: &Arc<Self>,
        provider: &dyn RealtimeVoiceProvider,
        talking: watch::Sender<bool>,
    ) {
        let dialogue = self.clone();
        let started = talking.clone();
        provider.on_speech_start(Arc::new(move |_| {
            {
                let mut user = crate::sync::lock(&dialogue.user);
                if *user.job.finalized.borrow() {
                    *user = Utterance::default();
                }
            }
            started.send_replace(true);
            Box::pin(async { Ok(()) })
        }));
        let dialogue = self.clone();
        provider.on_speech_end(Arc::new(move |_| {
            let mut user = crate::sync::lock(&dialogue.user);
            // GPT-Live ends a silent turn without a final transcription callback.
            if !*user.job.finalized.borrow() && user.words.trim().is_empty() {
                user.finish_empty();
            }
            talking.send_replace(false);
            Box::pin(async { Ok(()) })
        }));
    }

    fn subscribe(
        self: &Arc<Self>,
        provider: &dyn RealtimeVoiceProvider,
        events_tx: mpsc::Sender<Heard>,
        preview_tx: watch::Sender<InputPreview>,
        output: Arc<Output>,
    ) {
        // Pin the matching utterance on the provider's ordered callback queue.
        // The channel runs the reasoning backend asynchronously, possibly after
        // the user has already started speaking again.
        let handovers = self.clone();
        provider.on_delegation(Arc::new(move |_, id, target| {
            if target == roomkit_realtime::DelegationTarget::Integrator {
                handovers.pin(id);
            }
            Box::pin(async { Ok(()) })
        }));
        let transcript = events_tx;
        let user = self.clone();
        provider.on_transcription(Arc::new(move |_, text, role, done| {
            let event = match role {
                TranscriptionRole::User => user.user_words(text, done, &preview_tx),
                TranscriptionRole::Assistant => output.caption(done).map(|response| {
                    let last = crate::sync::lock(&user.user);
                    let anchor = (*last.job.finalized.borrow() || !last.words.is_empty())
                        .then(|| last.job.recorded.clone());
                    Heard::Caption(Caption::Words {
                        response,
                        text,
                        done,
                        user: anchor,
                    })
                }),
            };
            let tx = transcript.clone();
            Box::pin(async move {
                if let Some(event) = event {
                    let _ = tx.send(event).await;
                }
                Ok(())
            })
        }));
    }

    fn user_words(
        &self,
        text: String,
        done: bool,
        preview: &watch::Sender<InputPreview>,
    ) -> Option<Heard> {
        let mut user = crate::sync::lock(&self.user);
        if *user.job.finalized.borrow() {
            *user = Utterance::default();
        }
        if done {
            if text.trim().is_empty() {
                preview.send_replace(InputPreview::default());
                user.finish_empty();
                return None;
            }
            user.job.finalized.send_replace(true);
            preview.send_replace(InputPreview::new(&text, Some(user.job.recorded.clone())));
            return Some(Heard::User {
                text,
                recorded: user.job.recorded.clone(),
            });
        }
        // Local preview is bounded independently of the provider's final transcript.
        user.words.push_str(&text);
        if user.words.len() > 1024 {
            let cut = user.words.ceil_char_boundary(user.words.len() - 1024);
            user.words.drain(..cut);
        }
        preview.send_replace(InputPreview::new(&user.words, None));
        None
    }
}

impl ReasoningBackend for Dialogue {
    fn run(&self, request: ReasoningRequest) -> ReasoningStream<'_> {
        let matched = crate::sync::lock(&self.delegations).remove(&request.delegation_id);
        Box::pin(async_stream::try_stream! {
            let job = matched.ok_or("The delegated utterance is no longer available")?;
            let result = self.delegate(&job).await?;
            yield ReasoningOutput { text: result, spoken: true, is_final: true };
        })
    }
}

pub(crate) struct Call {
    pub(super) id: uuid::Uuid,
    pub(super) meter: Arc<Mutex<super::usage::Meter>>,
    pub(super) adapter: provider::Adapter,
    #[cfg(test)]
    pub(crate) channel: RealtimeVoiceChannel,
    pub(super) events: mpsc::Receiver<Heard>,
    preview: watch::Receiver<InputPreview>,
    preview_recorded: bool,
    output: Arc<Output>,
    talking: watch::Receiver<bool>,
    speaking: bool,
    pub(super) context: mpsc::Sender<String>,
    stop: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}

fn session_options(history: Vec<serde_json::Value>) -> StartSessionOptions {
    let mut opts = StartSessionOptions::default();
    opts.metadata.insert(
        "provider_config".into(),
        serde_json::json!({"history": history}),
    );
    opts
}

async fn serve_connected(
    session: &roomkit::voice::VoiceSession,
    provider: &dyn RealtimeVoiceProvider,
    failed: &CancellationToken,
    updates: &mut mpsc::Receiver<String>,
    events: &mpsc::Sender<Heard>,
) {
    let mut warned = false;
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            biased;
            () = failed.cancelled() => break,
            _ = tick.tick() => if session.state() == VoiceSessionState::Ended { break; },
            text = updates.recv() => {
                let Some(text) = text else { break };
                let options = roomkit_realtime::InjectTextOptions {role: "user".into(), silent: true};
                tokio::select! {
                    () = failed.cancelled() => break,
                    result = provider.inject_text(session, &text, &options) => {
                        use roomkit_realtime::InjectionStatus;
                        let warning = match result {
                            Ok(None) => continue,
                            Ok(Some(r)) if r.status == InjectionStatus::Sent => continue,
                            Ok(Some(r)) if r.reason.as_deref() == Some("gemini_duplex_text_unsupported") =>
                                "Gemini Live Duplex cannot receive typed updates during a call. Speak the update or restart voice to share recent chat.",
                            _ => "Voice could not confirm a chat update. Repeat it aloud if needed.",
                        };
                        if !warned {
                            warned = events.try_send(Heard::Warning(warning.into())).is_ok();
                        }
                    },
                }
            }
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Call {
    pub fn local_audio(
        dir: &std::path::Path,
        room: &str,
        history: Vec<serde_json::Value>,
    ) -> Result<Self> {
        let saved = Settings::load(dir)?.value;
        let connections = crate::profiles::voice_connections(dir)?;
        let agent = saved.active()?;
        let (adapter, connection) = provider::resolve(agent, &connections)?;
        agent.validate(adapter)?;
        let audio = Arc::new(LocalAudioBackend::new(saved.audio(adapter))?);
        let call = Self::open(
            room,
            history,
            adapter,
            agent.voice.clone(),
            |preview| adapter.build(agent, connection, preview),
            audio.clone(),
            |output| {
                let _speaker =
                    audio.on_audio_played(Arc::new(move |_, frame| output.played(&frame.data)));
            },
        )?;
        crate::sync::lock(&call.meter).price(&connection.base_url);
        Ok(call)
    }

    pub(crate) fn open(
        room: &str,
        history: Vec<serde_json::Value>,
        adapter: provider::Adapter,
        voice: String,
        build: impl FnOnce(InputPreviewCallback) -> Result<Arc<dyn RealtimeVoiceProvider>>,
        transport: Arc<dyn VoiceBackend>,
        observe_output: impl FnOnce(Arc<Output>),
    ) -> Result<Self> {
        let room = RoomId::new(room)?;
        let person = ParticipantId::new(crate::names::PERSON)?;
        let (events_tx, events) = mpsc::channel(32);
        let (preview_tx, preview) = watch::channel(InputPreview::default());
        let provider = build(InputPreview::observer(preview_tx.clone()))?;
        let meter = super::usage::listen(adapter, provider.as_ref(), events_tx.clone());
        let connected = meter.clone();
        let dialogue = Arc::new(Dialogue {
            user: Default::default(),
            delegations: Default::default(),
            events: events_tx.clone(),
        });
        let (ended, talking) = watch::channel(false);
        let output = Output::new(events_tx.clone());
        output.subscribe(&*provider);
        output.observe_interruptions(&*provider, adapter, transport.clone());
        dialogue.speech(&*provider, ended);
        observe_output(output.clone());
        dialogue.subscribe(&*provider, events_tx.clone(), preview_tx, output.clone());
        let stop = CancellationToken::new();
        let failed = stop.child_token();
        let reason = super::failure::observe(provider.as_ref(), failed.clone(), events_tx.clone());
        let profile = format!("{} · {voice}", provider.model_name());
        let channel = RealtimeVoiceChannel::new(
            ChannelId::new(adapter.id())?,
            provider.clone(),
            transport,
            RealtimeVoiceChannelOptions {
                input_sample_rate: adapter.input_rate(),
                output_sample_rate: 24_000,
                system_prompt: Some(PROMPT.into()),
                voice: Some(voice),
                emit_transcription_events: false,
                tool_recovery: false,
                ..dialogue.channel_options(adapter, provider.as_ref())
            },
        )?;
        let (context, mut updates) = mpsc::channel::<String>(32);
        #[cfg(test)]
        let observed_channel = channel.clone();
        let cancel = stop.clone();
        let task = tokio::spawn(async move {
            let opts = session_options(history);
            let call = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(None),
                s = channel.start_session(room, person, Arc::new(()), opts) =>
                    s.map_err(|e| Some(e.to_string())),
                () = failed.cancelled() => Err(None),
            };
            let message = match call {
                Ok(session) => {
                    crate::sync::lock(&connected).start();
                    let _ = events_tx.send(Heard::Listening).await;
                    serve_connected(&session, &*provider, &failed, &mut updates, &events_tx).await;
                    let failure = reason.borrow().clone();
                    crate::sync::lock(&connected).stop();
                    channel.end_session(&session).await;
                    failure.map_or_else(
                        || "Voice disconnected".to_owned(),
                        |why| format!("Voice interrupted ({profile}). {why}"),
                    )
                }
                Err(start) => {
                    let why = start
                        .filter(|s| s != "voice session ended during connection")
                        .map(|s| super::failure::describe("", &s))
                        .or_else(|| reason.borrow().clone())
                        .unwrap_or_else(|| "Connection cancelled.".to_owned());
                    format!("Voice could not start ({profile}). {why}")
                }
            };
            channel.close().await;
            if !cancel.is_cancelled() {
                let _ = events_tx.send(Heard::Ended(message)).await;
            }
        });
        Ok(Self {
            id: uuid::Uuid::new_v4(),
            meter,
            adapter,
            #[cfg(test)]
            channel: observed_channel,
            events,
            preview,
            preview_recorded: false,
            output,
            speaking: false,
            talking,
            context,
            stop,
            task: Some(task),
        })
    }

    pub(super) fn indicator(&mut self) -> Option<String> {
        let speaking = self.output.audible_now();
        let preview = self.preview.borrow_and_update();
        let recorded = preview
            .recorded
            .as_ref()
            .is_some_and(|r| r.borrow().is_some());
        let talking = self.talking.borrow_and_update();
        if speaking == self.speaking
            && recorded == self.preview_recorded
            && !preview.has_changed()
            && !talking.has_changed()
        {
            return None;
        }
        self.speaking = speaking;
        self.preview_recorded = recorded;
        let words = if recorded { "" } else { &preview.words };
        if *talking || !words.trim().is_empty() {
            return Some(format!("Mic › {words}"));
        }
        Some(if speaking {
            format!("{} · speaking", self.adapter.label())
        } else {
            "Mic · listening".into()
        })
    }

    /// Stop capture and drain callbacks while the provider tears down. A sender
    /// waiting for space in the event queue must be able to finish its callback.
    pub(super) async fn closing_event(&mut self) -> Option<Heard> {
        self.stop.cancel();
        if let Some(task) = &mut self.task {
            tokio::select! {
                biased;
                _ = task => self.task = None,
                event = self.events.recv() => return event,
            }
        }
        self.events.close();
        self.events.recv().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_blank_final_releases_its_delegation_without_running_the_coding_agent() {
        let (events, mut received) = mpsc::channel(1);
        let dialogue = Dialogue {
            user: Default::default(),
            delegations: Default::default(),
            events,
        };
        let job = crate::sync::lock(&dialogue.user).job.clone();
        let preview = watch::Sender::default();
        dialogue.user_words("maybe".into(), false, &preview);
        assert!(dialogue.user_words(" ".into(), true, &preview).is_none());
        assert!(preview.borrow().words.is_empty());
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), dialogue.delegate(&job)).await,
            Ok(Err(_))
        ));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn local_calls_cancel_echo_and_keep_the_microphone_open() -> Result<()> {
        let options = Settings::default().audio(provider::Adapter::GptLive);
        assert!(!options.mute_mic_during_playback);
        assert!(LocalAudioBackend::new(options)?.feeds_aec_reference());
        Ok(())
    }
}

#[cfg(test)]
mod gemini_tests;
