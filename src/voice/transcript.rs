//! Live captions and their durable projection onto the coding room's timeline.
use super::{Kit, audio::Recorded, output::Response, provider::Adapter};
use roomkit::{
    ConversationStore, UpdateEventOptions,
    model::{ChannelId, ChannelType, EventId, EventSource, RoomEvent, RoomId, TextContent},
};
use roomkit_tui::protocol::{ActorId, Event, Item, Message, MessageId, RowPosition, Snapshot};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const PREFIX: &str = "voice-reply-";
const PLAYED: &str = "voice_played";
const INTERRUPTED: &str = "voice_interrupted";
pub(super) const CUT: &str = "⏸ ";

fn id(scope: Option<Uuid>, response: Uuid) -> String {
    scope.map_or_else(
        || format!("{PREFIX}{response}"),
        |scope| format!("{PREFIX}{scope}:{response}"),
    )
}

pub(super) fn remove_legacy_badge(message: &mut Message) {
    if message.text.starts_with("🔊 ") {
        message.text.drain(.."🔊 ".len());
    }
}

pub(super) async fn style_input(kit: &Kit, room: &str, msg: &mut Message) {
    if let Some(op) = super::turns::operation(kit, room, &msg.id).await
        && let Some(turn) = op.strip_prefix("voice-heard-")
    {
        let scope = turn
            .split_once(':')
            .map_or("", |(call, _)| &turn[..=call.len()]);
        msg.id = MessageId::new(format!("voice-input-{scope}{}", msg.id));
    }
}

// Old GPT-Live captions predate provider-independent playback metadata.
pub(super) fn speech_provider(row: &RoomEvent) -> Option<&str> {
    let id = row.source.provider.as_deref()?;
    (row.metadata.get("voice_speech").and_then(|v| v.as_bool()) == Some(true)
        || (id == "gpt-live"
            && row
                .metadata
                .get("gpt_live_speech")
                .and_then(|v| v.as_bool())
                == Some(true)))
    .then_some(id)
}

fn playback_flag(row: &RoomEvent, flag: &str) -> Option<bool> {
    let legacy = if flag == PLAYED {
        "gpt_live_played"
    } else {
        "gpt_live_interrupted"
    };
    row.metadata
        .get(flag)
        .or_else(|| row.metadata.get(legacy))
        .and_then(|v| v.as_bool())
}

fn caption(
    id: &str,
    provider: &str,
    words: &str,
    played: bool,
    interrupted: bool,
    anchor: u64,
) -> Message {
    // The marker belongs to the interactive views. The model reads plain text.
    let words = words.strip_prefix("🔊 ").unwrap_or(words);
    let text = if interrupted {
        format!("{CUT}{words}")
    } else if played {
        format!("🔊 {words}")
    } else {
        words.to_owned()
    };
    let mut msg = Message::new(id, format!("voice:{provider}"), text);
    // A caption beginning at this boundary precedes later coding output anchored
    // there, even if that output committed before the transcript's final callback.
    msg.position = Some(RowPosition::stored(anchor.saturating_add(1), Some(anchor)));
    msg
}

struct Draft {
    scope: Option<Uuid>,
    adapter: Adapter,
    response: Response,
    words: String,
    anchor: u64,
    user: Option<Recorded>,
    done: bool,
    interrupted: bool,
}
impl Draft {
    fn user_index(&self) -> Option<u64> {
        self.user
            .as_ref()
            .and_then(|r| r.borrow().as_ref()?.as_ref().ok().copied())
    }
    fn position(&self) -> u64 {
        self.anchor.max(self.user_index().unwrap_or(0))
    }
    fn message(&self) -> Message {
        caption(
            &id(self.scope, self.response.id),
            self.adapter.id(),
            &self.words,
            self.response.played(),
            self.interrupted,
            self.position(),
        )
    }
}

#[derive(Default)]
pub(super) struct Transcript {
    pub(super) scope: Option<Uuid>,
    pub(super) adapter: Adapter,
    latest: u64,
    playback_start: Option<(Uuid, u64)>,
    code_drafts: BTreeMap<MessageId, u64>,
    captions: Vec<Draft>,
}

impl Transcript {
    pub fn observe(&mut self, event: &Event, room: &str) {
        match event {
            Event::Item { conversation, item } if conversation.as_str() == room => {
                self.seen(item.position())
            }
            Event::MessageFinalized {
                conversation,
                message,
                draft,
            } if conversation.as_str() == room => {
                self.code_drafts.remove(draft);
                self.seen(message.position);
            }
            Event::DraftPosition {
                conversation,
                message,
                follows_index,
                ..
            } if conversation.as_str() == room => {
                self.code_drafts.insert(message.clone(), *follows_index);
            }
            Event::TextDelta {
                conversation,
                message,
                text,
                ..
            } if conversation.as_str() == room && !text.trim().is_empty() => {
                if let Some(anchor) = self.code_drafts.remove(message) {
                    self.latest = self.latest.max(anchor.saturating_add(1));
                }
            }
            _ => {}
        }
    }
    fn seen(&mut self, position: Option<RowPosition>) {
        if let Some(p) = position {
            let (anchor, index) = p.key();
            self.latest = self
                .latest
                .max(if index == u64::MAX { anchor } else { index });
        }
    }
    fn start_index(&self, response: Uuid) -> u64 {
        self.playback_start
            .filter(|(id, _)| *id == response)
            .map_or(self.latest, |(_, anchor)| anchor)
    }
    pub fn words(
        &mut self,
        response: Response,
        user: Option<Recorded>,
        text: String,
        done: bool,
    ) -> Option<Message> {
        if text.trim().is_empty() && !self.captions.iter().any(|d| d.response.id == response.id) {
            return None;
        }
        let anchor = self.start_index(response.id);
        let at = self
            .captions
            .iter()
            .position(|d| d.response.id == response.id)
            .unwrap_or_else(|| {
                self.captions.push(Draft {
                    scope: self.scope,
                    adapter: self.adapter,
                    response,
                    user,
                    anchor,
                    words: String::new(),
                    done: false,
                    interrupted: false,
                });
                self.captions.len() - 1
            });
        let draft = &mut self.captions[at];
        if done {
            if !text.trim().is_empty() {
                draft.words = text;
            }
            draft.done = true;
        } else {
            draft.words.push_str(&text);
        }
        Some(draft.message())
    }
    pub fn link_user(&mut self, user: &Recorded) {
        // In full duplex, the first assistant fragment may beat input transcription.
        if let Some(draft) = self.captions.last_mut()
            && !draft.interrupted
            && draft.user.is_none()
        {
            draft.user = Some(user.clone());
        }
    }

    pub fn end(&mut self, id: Uuid) {
        if let Some(draft) = self.captions.iter_mut().find(|d| d.response.id == id) {
            draft.done = true;
        }
    }

    pub fn end_call(&mut self, awaiting_admission: impl Fn(&Recorded) -> bool) {
        for draft in &mut self.captions {
            draft.done = true;
            // A partial input will never receive a final after hangup. Keep anchors
            // for finalized utterances until their normal admission comes back.
            if draft
                .user
                .as_ref()
                .is_some_and(|u| u.borrow().is_none() && !awaiting_admission(u))
            {
                draft.user = None;
            }
        }
    }

    pub fn open(&self) -> impl Iterator<Item = Message> + '_ {
        self.captions.iter().map(Draft::message)
    }

    pub async fn finish(
        &mut self,
        kit: &Kit,
        room: &str,
        agent: &ActorId,
        closing: bool,
    ) -> crate::Result<Vec<Message>> {
        let mut messages = Vec::new();
        // Persist captions in the order their first fragments arrived. A second
        // response can finalize while the first still awaits its user's admission.
        while let Some(draft) = self.captions.first() {
            if !closing
                && (!draft.done || draft.user.as_ref().is_some_and(|u| u.borrow().is_none()))
            {
                break;
            }
            let key = draft.response.id;
            let room = RoomId::new(room)?;
            let mut source = EventSource::new(ChannelId::new(agent.as_str())?, ChannelType::AI);
            source.provider = Some(draft.adapter.id().into());
            let mut row =
                RoomEvent::new(room.clone(), source, TextContent::new(draft.words.clone()));
            row.id = EventId::new(id(draft.scope, key))?;
            row.metadata
                .insert("follows_index".into(), draft.position().into());
            row.metadata
                .insert(PLAYED.into(), draft.response.played().into());
            if draft.interrupted {
                row.metadata.insert(INTERRUPTED.into(), true.into());
            }
            row.metadata.insert("voice_speech".into(), true.into());
            row.metadata.insert("voice_order_version".into(), 2.into());
            let stored = kit.commit_event(&room, row, Default::default()).await?;
            self.latest = self.latest.max(stored.index);
            messages.push(draft.message());
            self.captions.remove(0);
        }
        Ok(messages)
    }

    pub async fn playback(
        &mut self,
        kit: &Kit,
        room: &str,
        response: &Response,
        interrupted: bool,
    ) -> crate::Result<Option<Message>> {
        if let Some(draft) = self
            .captions
            .iter_mut()
            .find(|d| d.response.id == response.id)
        {
            draft.interrupted |= interrupted;
            draft.done |= interrupted;
            return Ok(Some(draft.message()));
        }
        let key = EventId::new(id(self.scope, response.id))?;
        let Some(mut row) = kit.store().get_event(&key).await? else {
            // Audible output can precede its first word. Keep that boundary even
            // if a coding answer arrives before the provider sends the transcript.
            if interrupted {
                // Heard sound can be cut before the first transcript fragment.
                let draft = Draft {
                    scope: self.scope,
                    adapter: self.adapter,
                    response: response.clone(),
                    user: None,
                    anchor: self.start_index(response.id),
                    words: String::new(),
                    done: true,
                    interrupted: true,
                };
                let msg = draft.message();
                self.captions.push(draft);
                return Ok(Some(msg));
            }
            self.playback_start = Some((response.id, self.latest));
            return Ok(None);
        };
        let Some(provider) = speech_provider(&row) else {
            return Ok(None);
        };
        if row.room_id.as_str() != room
            || playback_flag(&row, if interrupted { INTERRUPTED } else { PLAYED }) == Some(true)
        {
            return Ok(None);
        }
        let anchor = row
            .metadata
            .get("follows_index")
            .and_then(|v| v.as_u64())
            .unwrap_or(row.index);
        let msg = caption(
            key.as_str(),
            provider,
            &roomkit_core::rules::transcoding::text_of(&row.content),
            true,
            interrupted,
            anchor,
        );
        row.metadata.insert(PLAYED.into(), true.into());
        if interrupted {
            row.metadata.insert(INTERRUPTED.into(), true.into());
        }
        kit.update_event(
            &row.room_id,
            &key,
            UpdateEventOptions {
                metadata: Some(row.metadata),
                ..Default::default()
            },
        )
        .await?;
        Ok(Some(msg))
    }

    pub async fn restore(&mut self, kit: &Kit, snapshot: &mut Snapshot) {
        self.restore_items(
            kit,
            snapshot.conversation.as_str(),
            snapshot.local_actor.as_ref(),
            &mut snapshot.items,
        )
        .await;
    }

    pub(super) async fn restore_items(
        &mut self,
        kit: &Kit,
        room: &str,
        local: Option<&ActorId>,
        items: &mut [Item],
    ) {
        let indices: BTreeSet<_> = items
            .iter()
            .filter_map(Item::position)
            .map(|p| p.key().1)
            .filter(|i| *i != u64::MAX)
            .collect();
        let people: BTreeSet<_> = items
            .iter()
            .filter_map(|item| match item {
                Item::Message(m) if local == Some(&m.actor) => Some(m.position?.key().1),
                _ => None,
            })
            .collect();
        self.latest = self.latest.max(indices.last().copied().unwrap_or_default());
        let mut reordered = false;
        for item in items.iter_mut() {
            let Item::Message(msg) = item else { continue };
            if local == Some(&msg.actor) {
                style_input(kit, room, msg).await;
                continue;
            }
            if !msg.id.as_str().starts_with(PREFIX) && !msg.text.starts_with("🔊 ") {
                continue;
            }
            let Ok(key) = EventId::new(msg.id.as_str()) else {
                continue;
            };
            let Ok(Some(row)) = kit.store().get_event(&key).await else {
                continue;
            };
            if row.room_id.as_str() != room {
                continue;
            }
            let Some(provider) = speech_provider(&row) else {
                if row.source.channel_type == ChannelType::AI {
                    remove_legacy_badge(msg);
                }
                continue;
            };
            let anchor = row
                .metadata
                .get("follows_index")
                .and_then(|v| v.as_u64())
                .unwrap_or_else(|| {
                    indices
                        .range(..row.index)
                        .next_back()
                        .copied()
                        .unwrap_or_default()
                });
            let anchor = if row.metadata.contains_key("voice_order_version") {
                anchor
            } else {
                anchor.max(
                    people
                        .range(..row.index)
                        .next_back()
                        .copied()
                        .unwrap_or_default(),
                )
            };
            // Earlier builds embedded a speaker emoji and recorded no playback evidence.
            let words = if playback_flag(&row, PLAYED).is_some() {
                &msg.text
            } else {
                msg.text.strip_prefix("🔊 ").unwrap_or(&msg.text)
            };
            *msg = caption(
                key.as_str(),
                provider,
                words,
                playback_flag(&row, PLAYED).unwrap_or(false),
                playback_flag(&row, INTERRUPTED) == Some(true),
                anchor,
            );
            reordered = true;
        }
        if reordered {
            order_captions(items);
        }
    }
}

fn order_captions(items: &mut [Item]) {
    // Leave unpositioned approvals and thinking in their original slots.
    let mut placed: Vec<_> = items
        .iter_mut()
        .filter(|i| i.position().is_some())
        .collect();
    let mut ordered: Vec<_> = placed
        .iter_mut()
        .map(|i| std::mem::replace(*i, Item::Unknown))
        .collect();
    ordered.sort_by_key(|i| {
        (
            i.position().map(RowPosition::key),
            !matches!(i, Item::Message(m) if m.actor.as_str().starts_with("voice:")),
        )
    });
    for (slot, item) in placed.drain(..).zip(ordered) {
        *slot = item;
    }
}
