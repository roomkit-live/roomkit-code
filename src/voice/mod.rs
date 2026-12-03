//! The optional terminal voice endpoint shares the existing view's command queue.
//! The keyboard and microphone therefore steer the same run and permission gate.
mod audio;
mod record;
pub(crate) use record::record;
mod turns;

use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroUsize,
    sync::mpsc::{TryRecvError, TrySendError},
    time::Duration,
};

use audio::{Call, Heard};
use roomkit::model::{ChannelId, ChannelType, EventSource, RoomEvent, RoomId, TextContent};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::{
    Client, Host, connection,
    protocol::{
        ActorId, BackgroundStatus, Command, Event, Item, Message, MessageId, OperationId, Request,
        RequestId, RowPosition,
    },
};
use tokio::sync::mpsc;

type Kit = roomkit::RoomKit<SqliteStore>;

pub(crate) fn connect(
    engine: Client,
    kit: Kit,
    capacity: NonZeroUsize,
) -> (Client, tokio::task::JoinHandle<()>) {
    connect_with(engine, kit, capacity, Box::new(Call::headset))
}

pub(crate) use audio::Call as VoiceCall;
pub(crate) type OpenCall =
    Box<dyn Fn(&str, Vec<serde_json::Value>) -> crate::Result<VoiceCall> + Send + Sync>;

pub(crate) fn connect_with(
    engine: Client,
    kit: Kit,
    capacity: NonZeroUsize,
    open: OpenCall,
) -> (Client, tokio::task::JoinHandle<()>) {
    let (client, view) = connection(capacity);
    let task = tokio::spawn(async move {
        let mut bridge = Bridge::new(kit, open);
        bridge.serve(engine, view).await;
        bridge.hang_up().await;
    });
    (client, task)
}

struct Bridge {
    open: OpenCall,
    kit: Kit,
    room: String,
    agent: ActorId,
    local: Option<ActorId>,
    call: Option<Call>,
    turns: turns::Turns,
    recording: BTreeMap<RequestId, audio::Recorded>,
    // UI requests count up from zero. Internal requests reserve the high end.
    next_voice: u64,
    original_status: Option<BackgroundStatus>,
    voice_label: String,
    history: VecDeque<(MessageId, serde_json::Value)>,
    events: VecDeque<Box<Event>>,
    commands: VecDeque<Request>,
}

impl Bridge {
    fn new(kit: Kit, open: OpenCall) -> Self {
        Self {
            open,
            kit,
            room: String::new(),
            agent: ActorId::default(),
            local: None,
            call: None,
            turns: Default::default(),
            recording: Default::default(),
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
    async fn serve(&mut self, engine: Client, view: Host) {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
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
            while let Some(request) = self.commands.pop_front() {
                match engine.try_send(request) {
                    Ok(()) => {}
                    Err(TrySendError::Full(request)) => {
                        self.commands.push_front(request);
                        break;
                    }
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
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

    fn emit(&mut self, event: Event) {
        self.events.push_back(Box::new(event));
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.emit(Event::Notice {
            conversation: self.room.clone().into(),
            text: text.into(),
        });
    }
    fn status(&mut self, label: &str) {
        let label = &label[..label.floor_char_boundary(label.len().min(250))];
        self.voice_label.clear();
        self.voice_label.push_str(label);
        self.emit(Event::BackgroundChanged {
            conversation: self.room.clone().into(),
            status: Some(BackgroundStatus::new(label, "voice", "stop")),
        });
    }
    async fn hang_up(&mut self) {
        if let Some(call) = self.call.take() {
            call.close().await;
        }
        self.turns = Default::default();
        self.recording.clear();
    }
    async fn request(&mut self, request: Request) {
        if let Command::Invoke { name, arguments } = &request.command
            && name == "voice"
            && request.conversation.as_str() == self.room
        {
            let result = self.control(arguments.trim()).await;
            self.emit(Event::Reply {
                request: request.id,
                error: result
                    .err()
                    .map(|e| roomkit_tui::protocol::Rejection::unavailable(e.to_string())),
            });
            return;
        }
        self.commands.push_back(request);
    }
    async fn control(&mut self, arg: &str) -> crate::Result<()> {
        match arg {
            "stop" => {
                self.hang_up().await;
                self.emit(Event::BackgroundChanged {
                    conversation: self.room.clone().into(),
                    status: self.original_status.clone(),
                });
                self.notice("Voice off");
            }
            "" | "start" if self.call.is_none() => {
                self.call = Some((self.open)(
                    &self.room,
                    self.history.iter().map(|(_, line)| line.clone()).collect(),
                )?);
                self.status("Mic · connecting");
            }
            "" | "start" => self.notice("Voice is active · /voice stop to hang up"),
            _ => return Err("Use /voice or /voice stop".into()),
        }
        Ok(())
    }
    fn remember(&mut self, message: &Message) -> bool {
        if self.history.iter().any(|(id, _)| *id == message.id) {
            return false;
        }

        let role = if self.local.as_ref() == Some(&message.actor) {
            "user"
        } else if message.actor == self.agent {
            "assistant"
        } else {
            return false;
        };
        let text: String = message.text.chars().take(1500).collect();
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
        match &mut event {
            Event::Snapshot(s) => {
                // Reattach only on an explicit /voice in the newly selected room.
                if self.room != s.conversation.as_str() || self.agent != s.selected_agent {
                    self.hang_up().await;
                    self.original_status = None;
                }
                self.room = s.conversation.to_string();
                self.agent = s.selected_agent.clone();
                self.local = s.local_actor.clone();
                self.history.clear();
                for item in &s.items {
                    if let Item::Message(m) = item {
                        self.remember(m);
                    }
                }
            }
            Event::Reply { request, error } if request.get() > self.next_voice => {
                self.reply(*request, error.as_ref());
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
            } if conversation.as_str() == self.room && self.remember(message) => {
                self.share_text(message).await;
            }
            _ => {}
        }
        let restore_microphone = self.call.is_some() && matches!(&event, Event::Snapshot(_));
        self.emit(event);
        if restore_microphone {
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

    fn reply(&mut self, request: RequestId, error: Option<&roomkit_tui::protocol::Rejection>) {
        if let Some(recorded) = self.recording.remove(&request) {
            recorded.send_replace(Some(match error {
                Some(e) => Err(e.message.clone()),
                None => Ok(()),
            }));
        }
        if let Some(error) = error {
            self.turns.rejected(request, error.message.clone());
            self.notice(format!("Voice message declined: {}", error.message));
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
        let preview = call
            .preview
            .has_changed()
            .unwrap_or(false)
            .then(|| call.preview.borrow_and_update().clone());
        let event = match call.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::error::TryRecvError::Disconnected) => {
                Some(Heard::Ended("Voice disconnected".into()))
            }
            Err(mpsc::error::TryRecvError::Empty) => None,
        };
        if let Some(words) = preview {
            if words.is_empty() {
                self.status("Mic · listening");
            } else {
                let recent = &words[words.ceil_char_boundary(words.len().saturating_sub(230))..];
                self.status(&format!("Mic › {recent}"));
            }
        }
        match event {
            None => {}
            Some(Heard::Listening) => self.status("Mic · listening"),
            Some(Heard::Ended(why)) => {
                let _ = self.control("stop").await;
                self.notice(why);
            }
            Some(Heard::User { text, recorded }) => {
                let id = RequestId::new(self.next_voice);
                self.next_voice -= 1;
                let operation = OperationId::new(format!("voice-heard-{}", uuid::Uuid::new_v4()));
                self.recording.insert(id, recorded);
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
            Some(Heard::Delegate(answer)) => {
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
            Some(Heard::Spoken(text)) => {
                if self.spoken(text).await.is_err() {
                    self.notice("Could not save the spoken response");
                }
            }
        }
    }
    async fn spoken(&mut self, text: String) -> crate::Result<()> {
        let text = format!("🔊 {text}");
        let room = RoomId::new(&self.room)?;
        let mut source = EventSource::new(ChannelId::new(self.agent.as_str())?, ChannelType::AI);
        source.provider = Some("gpt-live".into());
        let mut row = RoomEvent::new(room.clone(), source, TextContent::new(text.clone()));
        row.metadata
            .insert("gpt_live_speech".into(), serde_json::Value::Bool(true));
        // Store the words as an assistant contribution, including for the next
        // keyboard turn. Broadcasting here would make the agent answer itself.
        let stored = self
            .kit
            .commit_event(&room, row, Default::default())
            .await?;
        let mut message = Message::new(stored.id.to_string(), self.agent.clone(), text);
        message.position = Some(RowPosition::stored(stored.index, None));
        self.remember(&message);
        self.emit(Event::Item {
            conversation: self.room.clone().into(),
            item: Item::Message(message),
        });
        Ok(())
    }
}
