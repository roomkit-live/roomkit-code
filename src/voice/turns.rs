//! Correlate a spoken request with its real coding turn, including steering.
use std::collections::BTreeMap;

use roomkit::{ConversationStore, model::EventId};
use roomkit_tui::protocol::{ActorId, Event, MessageId, OperationId, RequestId, RunId, RunOutcome};

use super::{Kit, audio::Answer};

#[derive(Default)]
pub(super) struct Turns {
    requests: BTreeMap<RequestId, Pending>,
    drafts: BTreeMap<MessageId, RunId>,
    active: Option<OperationId>,
}
struct Pending {
    operation: OperationId,
    answer: Answer,
    run: Option<RunId>,
    text: Option<String>,
}
impl Turns {
    pub fn is_delegated(&self) -> bool {
        self.requests
            .values()
            .any(|p| Some(&p.operation) == self.active.as_ref())
    }

    pub fn insert(&mut self, request: RequestId, operation: OperationId, answer: Answer) {
        self.requests.insert(
            request,
            Pending {
                operation,
                answer,
                run: None,
                text: None,
            },
        );
    }

    pub fn observe(&mut self, room: &str, agent: &ActorId, event: &Event) {
        if self.requests.is_empty() {
            return;
        }
        match event {
            Event::OperationStarted {
                conversation,
                operation,
            } if conversation.as_str() == room => {
                self.active = Some(operation.clone());
            }
            Event::RunStarted {
                conversation, run, ..
            } if conversation.as_str() == room => {
                for pending in self
                    .requests
                    .values_mut()
                    .filter(|p| self.active.as_ref() == Some(&p.operation) && p.run.is_none())
                {
                    pending.run = Some(run.clone());
                }
            }
            Event::DraftPosition {
                conversation,
                message,
                run,
                ..
            }
            | Event::TextDelta {
                conversation,
                message,
                run,
                ..
            } if conversation.as_str() == room => {
                self.drafts.insert(message.clone(), run.clone());
            }
            Event::MessageFinalized {
                conversation,
                message,
                draft,
            } if conversation.as_str() == room && message.actor == *agent => {
                if let Some(run) = self.drafts.remove(draft) {
                    for pending in self
                        .requests
                        .values_mut()
                        .filter(|p| p.run.as_ref() == Some(&run))
                    {
                        pending.text = Some(message.text.chars().take(2400).collect());
                    }
                }
            }
            Event::RunFinished {
                conversation,
                run,
                outcome,
            } if conversation.as_str() == room => {
                self.drafts.retain(|_, r| r != run);
                self.requests.retain(|_, p| {
                    if p.run.as_ref() != Some(run) {
                        return true;
                    }
                    let answer = match outcome {
                        RunOutcome::Completed => p.text.take().unwrap_or_else(|| {
                            "The turn ended without a text answer. Refer to the conversation."
                                .into()
                        }),
                        RunOutcome::Interrupted => "The user interrupted the work.".into(),
                        _ => "The work did not finish successfully. Refer to the conversation."
                            .into(),
                    };
                    p.answer.send_replace(Some(answer));
                    false
                });
            }
            Event::OperationFinished {
                operation, outcome, ..
            } => {
                self.requests.retain(|_, p| {
                    if p.operation != *operation
                        || (*outcome == RunOutcome::Completed && p.run.is_some())
                    {
                        return true;
                    }
                    p.answer
                        .send_replace(Some("The request ended without a result.".into()));
                    false
                });
            }
            _ => {}
        }
    }
    pub fn reject(&mut self, id: RequestId, reason: &str) -> bool {
        let Some(p) = self.requests.remove(&id) else {
            return false;
        };
        p.answer.send_replace(Some(reason.to_owned()));
        true
    }
}

/// The host keys persisted submissions by room, channel, sender and operation.
pub(super) async fn operation(kit: &Kit, room: &str, message: &MessageId) -> Option<String> {
    let id = EventId::new(message.as_str()).ok()?;
    let row = kit.store().get_event(&id).await.ok()??;
    recorded_operation(&row, room)
}

pub(super) fn recorded_operation(row: &roomkit::model::RoomEvent, room: &str) -> Option<String> {
    let [key_room, channel, person, operation] =
        serde_json::from_str::<[String; 4]>(row.idempotency_key.as_deref()?).ok()?;
    (row.room_id.as_str() == room
        && key_room == room
        && channel == crate::names::TERMINAL
        && person == crate::names::PERSON)
        .then_some(operation)
}
