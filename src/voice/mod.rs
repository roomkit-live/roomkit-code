//! Both interactive frontends attach voice to the existing view's command queue.
//! The keyboard and microphone therefore steer the same run and permission gate.
mod audio;
mod failure;
pub(crate) mod history;
mod output;
mod provider;
#[cfg(test)]
pub(crate) use provider::Adapter as VoiceAdapter;
mod settings;
#[cfg(test)]
pub(crate) use output::Output as VoiceOutput;
mod record;
mod transcript;
pub(crate) use record::record;
mod turns;
pub(crate) mod usage;

use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::mpsc::{TryRecvError, TrySendError},
    time::Duration,
};

use audio::{Call, Caption, Heard};
use roomkit::{
    ConversationStore,
    model::{ChannelId, RoomId},
};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::{
    Client, Host, connection,
    protocol::{
        ActorId, BackgroundStatus, Command, Event, Item, Message, MessageId, OperationId, Request,
        RequestId,
    },
};
use tokio::sync::mpsc;

type Kit = roomkit::RoomKit<SqliteStore>;

/// Match the initial transcript's styling without feeding older messages to a live call.
pub(crate) async fn restore_earlier(kit: &Kit, room: &RoomId, items: &mut [Item]) {
    let local = ActorId::new(format!("person:{}", crate::names::PERSON));
    transcript::Transcript::default()
        .restore_items(kit, room.as_str(), Some(&local), items)
        .await;
}

pub(crate) fn check_connection(p: &crate::profiles::model::Provider) -> Result<(), &'static str> {
    provider::Adapter::for_connection(p).map(|_| ())
}

pub(crate) fn connect(
    engine: Client,
    kit: Kit,
    capacity: NonZeroUsize,
    state_dir: PathBuf,
) -> (Client, tokio::task::JoinHandle<()>) {
    connect_with(
        engine,
        kit,
        capacity,
        state_dir,
        Box::new(Call::local_audio),
    )
}

pub(crate) use audio::Call as VoiceCall;
pub(crate) type OpenCall =
    Box<dyn Fn(&Path, &str, Vec<serde_json::Value>) -> crate::Result<VoiceCall> + Send + Sync>;

pub(crate) fn connect_with(
    engine: Client,
    kit: Kit,
    capacity: NonZeroUsize,
    state_dir: PathBuf,
    open: OpenCall,
) -> (Client, tokio::task::JoinHandle<()>) {
    let (client, view) = connection(capacity);
    let task = tokio::spawn(async move {
        let mut engine = engine;
        let mut bridge = Bridge::new(kit, state_dir, open);
        bridge.serve(&mut engine, view).await;
        bridge.detach(&mut engine).await;
    });
    (client, task)
}

struct Bridge {
    state_dir: PathBuf,
    editor: Option<settings::Editor>,
    open: OpenCall,
    kit: Kit,
    room: String,
    agent: ActorId,
    local: Option<ActorId>,
    call: Option<Call>,
    turns: turns::Turns,
    recording: BTreeMap<RequestId, (OperationId, audio::Recorded)>,
    transcript: transcript::Transcript,
    // UI requests count up from zero. Internal requests reserve the high end.
    next_voice: u64,
    original_status: Option<BackgroundStatus>,
    voice_label: String,
    history: VecDeque<(MessageId, serde_json::Value)>,
    events: VecDeque<Box<Event>>,
    commands: VecDeque<Request>,
}

impl Bridge {
    fn new(kit: Kit, state_dir: PathBuf, open: OpenCall) -> Self {
        Self {
            state_dir,
            editor: None,
            open,
            kit,
            room: String::new(),
            agent: ActorId::default(),
            local: None,
            call: None,
            turns: Default::default(),
            recording: Default::default(),
            transcript: Default::default(),
            next_voice: u64::MAX,
            original_status: None,
            voice_label: String::new(),
            history: VecDeque::new(),
            events: VecDeque::new(),
            commands: VecDeque::new(),
        }
    }
    // Bounded batches in both directions keep the audio, keyboard and host
    // responsive even if the screen is temporarily slower than a tool stream.
    async fn serve(&mut self, engine: &mut Client, view: Host) {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            for _ in 0..64 {
                if self.events.len() >= 128 {
                    break;
                }
                match engine.try_recv() {
                    Ok(event) => self.observe(event).await,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if self.events.len() < 128 && self.commands.len() < 64 {
                self.listen().await;
            }
            for _ in 0..64 {
                if self.events.len() >= 128 || self.commands.len() >= 64 {
                    break;
                }
                match view.try_recv() {
                    Ok(request) => self.request(request).await,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if !self.send_commands(engine) {
                return;
            }
            while let Some(event) = self.events.pop_front() {
                match view.try_send(*event) {
                    Ok(()) => {}
                    Err(TrySendError::Full(event)) => {
                        self.events.push_front(event);
                        break;
                    }
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
        }
    }

    fn send_commands(&mut self, engine: &Client) -> bool {
        while let Some(request) = self.commands.pop_front() {
            match engine.try_send(request) {
                Ok(()) => {}
                Err(TrySendError::Full(request)) => {
                    self.commands.push_front(request);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => return false,
            }
        }
        true
    }

    async fn detach(&mut self, engine: &mut Client) {
        self.hang_up().await;
        // The view has already closed. Finish admissions for accepted speech
        // while the host is attached, without starting any queued coding work.
        self.commands.retain(|r| self.recording.contains_key(&r.id));
        while !self.recording.is_empty() && self.send_commands(engine) {
            match engine.try_recv() {
                Ok(Event::Reply { request, error }) if self.recording.contains_key(&request) => {
                    self.reply(request, error.as_ref()).await;
                }
                Ok(_) => {}
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
        self.finish_captions(true).await;
    }

    fn emit(&mut self, event: Event) {
        self.events.push_back(Box::new(event));
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.emit(Event::Notice {
            error: true,
            conversation: self.room.clone().into(),
            text: text.into(),
        });
    }
    fn status(&mut self, label: &str) {
        let label = &label[..label.floor_char_boundary(label.len().min(250))];
        if self.voice_label == label {
            return;
        }
        self.voice_label.clear();
        self.voice_label.push_str(label);
        self.emit(Event::BackgroundChanged {
            conversation: self.room.clone().into(),
            status: Some(BackgroundStatus::new(label, "voice", "stop")),
        });
    }
    async fn hang_up(&mut self) {
        if let Some(mut call) = self.call.take() {
            while let Some(event) = call.closing_event().await {
                match event {
                    Heard::User { text, recorded } => self.record_user(text, recorded),
                    Heard::Caption(event) => self.caption_event(event).await,
                    _ => {}
                }
            }
            if self.save_meter(&call).await.is_err() {
                self.notice("Could not save voice usage");
            }
            self.transcript.end_call(|user| {
                self.recording
                    .values()
                    .any(|(_, pending)| user.same_channel(pending))
            });
            self.finish_captions(false).await;
        }
        // Once capture has stopped, only work already submitted to the host continues.
        self.commands.retain(|r| {
            r.id.get() <= self.next_voice || !matches!(r.command, Command::Answer { .. })
        });
        self.turns = Default::default();
        self.voice_label.clear();
    }
    async fn request(&mut self, mut request: Request) {
        if request.conversation.as_str() == self.room {
            let result = match &request.command {
                Command::Invoke { name, arguments }
                    if name == "voice" && arguments.starts_with("settings:") =>
                {
                    let next = crate::sync::blocking(|| {
                        self.editor
                            .as_mut()
                            .ok_or("Reopen /voice settings")?
                            .choose(&self.state_dir, arguments)
                    });
                    match next {
                        Ok(Some(event)) => {
                            self.emit(event);
                            Ok(())
                        }
                        Ok(None) => {
                            let Some(editor) = &self.editor else { return };
                            request.command = Command::Invoke {
                                name: "providers".into(),
                                arguments: format!("add-voice:{}", editor.menu_id()),
                            };
                            self.commands.push_back(request);
                            return;
                        }
                        Err(error) => Err(error),
                    }
                }
                Command::Invoke { name, arguments } if name == "voice" => {
                    self.control(arguments.trim()).await
                }
                Command::SubmitForm { name, form, values } if name == "voice" => {
                    self.save_settings(form, values)
                }
                _ => {
                    self.commands.push_back(request);
                    return;
                }
            };
            self.emit(Event::Reply {
                request: request.id,
                error: result
                    .err()
                    .map(|e| roomkit_tui::protocol::Rejection::unavailable(e.to_string())),
            });
        } else {
            self.commands.push_back(request);
        }
    }
    fn save_settings(
        &mut self,
        form: &str,
        values: &roomkit_tui::protocol::FormValues,
    ) -> crate::Result<()> {
        let editor = self
            .editor
            .as_mut()
            .ok_or("Reopen /voice settings before saving")?;
        let event = editor.submit(&self.state_dir, form, values)?;
        self.emit(event);
        Ok(())
    }
    async fn control(&mut self, arg: &str) -> crate::Result<()> {
        match (arg, self.call.is_some()) {
            ("settings" | "config", _) => {
                let mut editor =
                    crate::sync::blocking(|| settings::Editor::open(&self.state_dir, &self.room))?;
                self.emit(editor.home());
                self.editor = Some(editor);
            }
            ("dismiss-settings", _) => {
                self.editor = None;
            }
            ("stop", _) | ("toggle", true) => {
                self.hang_up().await;
                self.emit(Event::BackgroundChanged {
                    conversation: self.room.clone().into(),
                    status: self.original_status.clone(),
                });
            }
            ("" | "start" | "toggle", false) => {
                let call = (self.open)(
                    &self.state_dir,
                    &self.room,
                    self.history.iter().map(|(_, line)| line.clone()).collect(),
                )?;
                self.transcript.scope = Some(call.id);
                self.transcript.adapter = call.adapter;
                self.call = Some(call);
                self.status("Mic · connecting");
            }
            ("" | "start", true) => {}
            _ => return Err("Use /voice, /voice settings, /voice stop or /voice toggle".into()),
        }
        Ok(())
    }
    fn remember(&mut self, message: &Message) -> bool {
        let role = if self.local.as_ref() == Some(&message.actor) {
            "user"
        } else if message.actor == self.agent || message.actor.as_str().starts_with("voice:") {
            "assistant"
        } else {
            return false;
        };
        let interrupted = message.actor.as_str().starts_with("voice:")
            && message.text.starts_with(transcript::CUT);
        let body = if interrupted {
            message.text.trim_start_matches(transcript::CUT)
        } else if role == "assistant" {
            message.text.strip_prefix("🔊 ").unwrap_or(&message.text)
        } else {
            &message.text
        };
        let mut text: String = body.chars().take(1500).collect();
        if interrupted {
            text.push_str(" [speech interrupted by user]");
        }
        if let Some((_, entry)) = self.history.iter_mut().find(|(id, _)| *id == message.id) {
            if interrupted {
                entry["text"] = text.into();
            }
            return false;
        }
        if self.history.len() == 16 {
            self.history.pop_front();
        }
        self.history.push_back((
            message.id.clone(),
            serde_json::json!({"role":role, "text":text}),
        ));
        true
    }

    async fn observe(&mut self, mut event: Event) {
        if self.call.is_some() {
            self.turns.observe(&self.room, &self.agent, &event);
        }
        self.transcript.observe(&event, &self.room);
        match &mut event {
            Event::Snapshot(s) => {
                self.snapshot(s).await;
            }
            Event::Reply { request, error } if request.get() > self.next_voice => {
                self.reply(*request, error.as_ref()).await;
                return;
            }
            Event::BackgroundChanged {
                conversation,
                status,
            } if conversation.as_str() == self.room => {
                self.original_status.clone_from(status);
                if self.call.is_some() {
                    return;
                }
            }
            Event::MessageFinalized {
                conversation,
                message,
                ..
            }
            | Event::Item {
                conversation,
                item: Item::Message(message),
            } if conversation.as_str() == self.room => {
                self.project_message(message).await;
            }
            _ => {}
        }
        let restore_microphone = self.call.is_some() && matches!(&event, Event::Snapshot(_));
        self.emit(event);
        if restore_microphone {
            self.show_open_captions();
            self.emit(Event::BackgroundChanged {
                conversation: self.room.clone().into(),
                status: Some(BackgroundStatus::new(
                    self.voice_label.clone(),
                    "voice",
                    "stop",
                )),
            });
        }
    }

    async fn snapshot(&mut self, s: &mut roomkit_tui::protocol::Snapshot) {
        // Reattach only on an explicit /voice in the newly selected room.
        if self.room != s.conversation.as_str() || self.agent != s.selected_agent {
            self.hang_up().await;
            // Callbacks received after the host switched cannot be admitted under
            // the previous role. Never forward them to the newly selected agent.
            self.commands
                .retain(|r| !self.recording.contains_key(&r.id));
            self.finish_captions(true).await;
            self.recording.clear();
            self.editor = None;
            self.original_status = None;
            self.transcript = Default::default();
        }
        self.room = s.conversation.to_string();
        self.agent = s.selected_agent.clone();
        self.local = s.local_actor.clone();
        for adapter in [provider::Adapter::GptLive, provider::Adapter::GeminiLive] {
            let speaker = ActorId::new(format!("voice:{}", adapter.id()));
            if s.actors.len() < roomkit_tui::protocol::limits::MAX_SNAPSHOT_ENTRIES
                && !s.actors.iter().any(|actor| actor.id == speaker)
            {
                s.actors
                    .push(roomkit_tui::protocol::Actor::new(speaker, adapter.label()));
            }
        }
        self.transcript.restore(&self.kit, s).await;
        self.history.clear();
        for item in &s.items {
            if let Item::Message(m) = item {
                self.remember(m);
            }
        }
    }

    async fn reply(
        &mut self,
        request: RequestId,
        error: Option<&roomkit_tui::protocol::Rejection>,
    ) {
        let pending = self.recording.remove(&request);
        let was_recording = pending.is_some();
        if let Some((op, recorded)) = pending {
            recorded.send_replace(Some(match error {
                Some(e) => Err(e.message.clone()),
                None => self.recorded_index(&op).await.map_err(|e| e.to_string()),
            }));
            // The user's durable index is now known. Move any overlapping live
            // caption behind this question, even during a pause between tokens.
            self.show_open_captions();
        }
        self.finish_captions(false).await;
        if let Some(error) = error
            && (was_recording || self.turns.reject(request, &error.message))
        {
            self.notice(format!("Voice message declined: {}", error.message));
        }
    }

    async fn recorded_index(&self, op: &OperationId) -> crate::Result<u64> {
        let channel = ChannelId::new(crate::names::TERMINAL)?;
        let key = serde_json::json!([
            self.room,
            channel.as_str(),
            crate::names::PERSON,
            op.as_str()
        ])
        .to_string();
        Ok(self
            .kit
            .store()
            .get_event_by_idempotency_key(&RoomId::new(&self.room)?, &key, Some(&channel))
            .await?
            .ok_or("Voice transcript has no stored position")?
            .index)
    }

    async fn project_message(&mut self, message: &mut Message) {
        if self.local.as_ref() == Some(&message.actor) {
            transcript::style_input(&self.kit, &self.room, message).await;
        }
        if message.actor == self.agent {
            transcript::remove_legacy_badge(message);
        }
        if self.remember(message) {
            self.share_text(message).await;
        }
    }

    async fn share_text(&self, message: &Message) {
        let Some(call) = &self.call else { return };
        let speaker = if message.actor == self.agent {
            // A delegated result arrives through the reasoning backend. Spoken
            // replies are remembered as they are saved and never echoed back.
            if self.turns.is_delegated() {
                return;
            }
            "Coding agent"
        } else if self.local.as_ref() == Some(&message.actor)
            && !message.id.as_str().starts_with("voice-input-")
            && turns::operation(&self.kit, &self.room, &message.id)
                .await
                .is_some_and(|op| !op.starts_with("voice-heard-"))
        {
            "User at the keyboard"
        } else {
            return;
        };
        let text: String = message.text.chars().take(1500).collect();
        let _ = call.context.try_send(format!("{speaker}: {text}"));
    }

    async fn listen(&mut self) {
        let Some(call) = &mut self.call else { return };
        if let Some(label) = call.indicator() {
            self.status(&label);
        }
        for _ in 0..32 {
            let Some(call) = &mut self.call else { break };
            let event = match call.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    Heard::Ended("Voice disconnected".into())
                }
            };
            self.heard(event).await;
        }
    }

    async fn save_meter(&self, call: &Call) -> crate::Result<()> {
        let report = crate::sync::lock(&call.meter).snapshot();
        if let Some(report) = report {
            usage::save(&self.kit, &self.room, call.id, report).await?;
        }
        Ok(())
    }

    async fn heard(&mut self, event: Heard) {
        if matches!(event, Heard::Listening | Heard::Usage)
            && let Some(call) = &self.call
            && self.save_meter(call).await.is_err()
        {
            self.notice("Could not save voice usage");
        }
        match event {
            Heard::Listening => self.status("Mic · listening"),
            Heard::Usage => {}
            Heard::Warning(why) => self.notice(why),
            Heard::Ended(why) => {
                let _ = self.control("stop").await;
                self.notice(why);
            }
            Heard::User { text, recorded } => self.record_user(text, recorded),
            Heard::Delegate(answer) => {
                let id = RequestId::new(self.next_voice);
                self.next_voice -= 1;
                let operation = OperationId::new(format!("voice-work-{}", uuid::Uuid::new_v4()));
                self.turns.insert(id, operation.clone(), answer);
                self.commands.push_back(Request::new(
                    id,
                    operation,
                    self.room.clone(),
                    Command::Answer {
                        agent: self.agent.clone(),
                    },
                ));
            }
            Heard::Caption(event) => self.caption_event(event).await,
        }
        self.finish_captions(false).await;
    }

    fn record_user(&mut self, text: String, recorded: audio::Recorded) {
        self.transcript.link_user(&recorded);
        let id = RequestId::new(self.next_voice);
        self.next_voice -= 1;
        let turn = uuid::Uuid::new_v4();
        let operation = OperationId::new(match self.transcript.scope {
            Some(call) => format!("voice-heard-{call}:{turn}"),
            None => format!("voice-heard-{turn}"),
        });
        self.recording.insert(id, (operation.clone(), recorded));
        self.commands.push_back(Request::new(
            id,
            operation,
            self.room.clone(),
            Command::Invoke {
                name: "voice".into(),
                arguments: text,
            },
        ));
    }

    async fn caption_event(&mut self, event: Caption) {
        let interrupted = matches!(event, Caption::Interrupted(_));
        match event {
            Caption::Words {
                response,
                text,
                done,
                user,
            } => {
                if let Some(line) = self.transcript.words(response, user, text, done) {
                    self.show_caption(line);
                }
            }
            Caption::End(id) => self.transcript.end(id),
            Caption::Played(response) | Caption::Interrupted(response) => {
                match self
                    .transcript
                    .playback(&self.kit, &self.room, &response, interrupted)
                    .await
                {
                    Ok(Some(line)) => {
                        if interrupted {
                            // The row may have finalized while sound was still buffered.
                            if let Some(call) = &self.call {
                                let words = line.text.trim_start_matches(transcript::CUT);
                                let tail = &words
                                    [words.ceil_char_boundary(words.len().saturating_sub(480))..];
                                let _ = call.context.try_send(format!(
                                    "The user interrupted your spoken reply here: {tail}"
                                ));
                            }
                            // Only update an existing history entry. Open captions
                            // join the reconnect history once their turn is stored.
                            if self.history.iter().any(|(id, _)| *id == line.id) {
                                self.remember(&line);
                            }
                        }
                        self.show_caption(line);
                    }
                    Err(_) => self.notice("Could not save voice playback status"),
                    Ok(None) => {}
                }
            }
        }
    }
    fn show_open_captions(&mut self) {
        let open: Vec<_> = self.transcript.open().collect();
        for line in open {
            self.show_caption(line);
        }
    }
    fn show_caption(&mut self, message: Message) {
        self.emit(Event::Item {
            conversation: self.room.clone().into(),
            item: Item::Message(message),
        });
    }
    async fn finish_captions(&mut self, closing: bool) {
        match self
            .transcript
            .finish(&self.kit, &self.room, &self.agent, closing)
            .await
        {
            Ok(lines) => {
                for line in lines {
                    self.remember(&line);
                    self.show_caption(line);
                }
            }
            Err(_) => self.notice("Could not save the voice transcript"),
        }
    }
}
