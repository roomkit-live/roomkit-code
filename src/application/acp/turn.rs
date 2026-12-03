//! Keep receiving editor controls while the host runs or waits for a decision.

use super::{Input, Peer, Responder, acp, display, failed, invalid};
use acp::v1::schema::*;
use host::{Command, Decision, Event, PermissionId, RequestId, RunId, RunOutcome};
use roomkit_tui::{Client, protocol as host};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;
use tokio::{
    sync::mpsc,
    task::{AbortHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

struct Turn {
    reply: Responder<PromptResponse>,
    request: RequestId,
    operation: host::OperationId,
    trigger: Option<host::MessageId>,
    finished: bool,
    failed: bool,
    cancelled: bool,
    notice: Option<String>,
    live: BTreeSet<RunId>,
    streamed: BTreeSet<host::MessageId>,
    tools: BTreeSet<String>,
}

pub(super) struct Driver {
    id: SessionId,
    agent: host::ActorId,
    client: Client,
    peer: Peer,
    sequence: u64,
    turn: Option<Turn>,
    decisions: JoinSet<(PermissionId, Decision)>,
    pending: BTreeMap<PermissionId, AbortHandle>,
}

impl Driver {
    pub fn new(
        app: &crate::application::Application,
        client: Client,
        peer: Peer,
        id: SessionId,
    ) -> Self {
        Self {
            id,
            agent: app.view.agent.as_str().into(),
            client,
            peer,
            sequence: 0,
            turn: None,
            decisions: JoinSet::new(),
            pending: BTreeMap::new(),
        }
    }

    pub async fn serve(
        mut self,
        mut input: mpsc::Receiver<Input>,
        stop: &CancellationToken,
        app: &crate::application::Application,
    ) {
        let mut closing = false;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let result = tokio::select! {
                () = stop.cancelled() => break,
                control = input.recv() => match control {
                    Some(Input::Prompt(request, reply)) if !closing => self.submit(request, *reply),
                    Some(Input::Prompt(_, reply)) => reply.respond_with_error(failed("Session is closing")),
                    Some(Input::Cancel) => self.cancel(),
                    Some(Input::Close) => { closing = true; self.cancel() },
                    None => break,
                },
                Some(answer) = self.decisions.join_next(), if !self.decisions.is_empty() => {
                    if let Ok((permission, decision)) = answer
                        && self.pending.remove(&permission).is_some() {
                        self.command(Command::Decide { permission, decision }).map(|_| ())
                    } else { Ok(()) }
                }
                _ = tick.tick() => self.drain(),
            };
            if let Err(error) = result {
                if let Some(turn) = self.turn.take() {
                    let _ = turn.reply.respond_with_error(error);
                }
                break;
            }
            if self.finish_ready(app).await.is_err() {
                break;
            }
            if closing && self.turn.is_none() {
                break;
            }
        }
    }

    async fn finish_ready(&mut self, app: &crate::application::Application) -> acp::Result<()> {
        let Some(mut turn) = self.turn.take_if(|t| t.finished && t.live.is_empty()) else {
            return Ok(());
        };
        let reason = turn.outcome(app).await;
        turn.reply
            .respond_with_result(reason.map(PromptResponse::new))
    }

    fn submit(
        &mut self,
        request: PromptRequest,
        reply: Responder<PromptResponse>,
    ) -> acp::Result<()> {
        if self.turn.is_some() {
            return reply.respond_with_error(invalid("Another prompt is active in this session"));
        }
        let text = match display::prompt(request.prompt) {
            Ok(text) => text,
            Err(error) => return reply.respond_with_error(error),
        };
        let (request, operation) = match self.command(Command::Submit {
            agent: self.agent.clone(),
            text,
        }) {
            Ok(sent) => sent,
            Err(error) => return reply.respond_with_error(error),
        };
        self.turn = Some(Turn {
            reply,
            request,
            operation,
            trigger: None,
            finished: false,
            failed: false,
            cancelled: false,
            notice: None,
            live: BTreeSet::new(),
            streamed: BTreeSet::new(),
            tools: BTreeSet::new(),
        });
        Ok(())
    }

    fn command(&mut self, command: Command) -> acp::Result<(RequestId, host::OperationId)> {
        self.sequence += 1;
        let request = RequestId::new(self.sequence);
        let operation: host::OperationId = format!("acp-{}", uuid::Uuid::new_v4()).into();
        self.client
            .try_send(host::Request::new(
                request,
                operation.clone(),
                self.id.0.as_ref(),
                command,
            ))
            .map_err(|_| failed("The Code session cannot accept the command"))?;
        Ok((request, operation))
    }

    fn cancel(&mut self) -> acp::Result<()> {
        let Some(turn) = &mut self.turn else {
            return Ok(());
        };
        if turn.cancelled {
            return Ok(());
        }
        turn.cancelled = true;
        for run in turn.live.clone() {
            self.command(Command::Interrupt { run })?;
        }
        // Late client decisions cannot authorize a cancelled turn.
        self.decisions.abort_all();
        self.pending.clear();
        Ok(())
    }

    fn drain(&mut self) -> acp::Result<()> {
        // Bound each pass so a busy stream still services cancel and close.
        for _ in 0..256 {
            match self.client.try_recv() {
                Ok(event) => self.event(event)?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(failed("Code session disconnected")),
            }
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> acp::Result<()> {
        if let Event::PermissionRequested { permission, .. } = event {
            return self.review(permission);
        }
        if let Event::PermissionResolved { permission, .. } = event {
            if let Some(task) = self.pending.remove(&permission) {
                task.abort();
            }
            return Ok(());
        }
        let Some(turn) = self.turn.as_mut() else {
            return Ok(());
        };
        let update = match event {
            Event::TextDelta {
                message,
                actor,
                text,
                ..
            } if actor == self.agent => {
                turn.streamed.insert(message.clone());
                Some(display::text_chunk(&message, text))
            }
            Event::MessageFinalized { draft, message, .. } if message.actor == self.agent => {
                (!turn.streamed.remove(&draft) && !message.text.is_empty())
                    .then(|| display::text_chunk(&message.id, message.text))
            }
            Event::Item {
                item: host::Item::Tool { run, call, .. },
                ..
            } => Some(display::tool(&mut turn.tools, &run, call)),
            Event::RunStarted { run, answers, .. } => {
                if turn.trigger.is_none() {
                    turn.trigger = answers;
                }
                turn.live.insert(run.clone());
                if turn.cancelled {
                    self.command(Command::Interrupt { run })?;
                }
                None
            }
            Event::RunFinished { run, outcome, .. } => {
                turn.live.remove(&run);
                turn.failed |= outcome != RunOutcome::Completed;
                None
            }
            Event::OperationFinished {
                operation, outcome, ..
            } if turn.operation == operation => {
                turn.finished = true;
                turn.failed |= outcome != RunOutcome::Completed;
                None
            }
            Event::Reply {
                request,
                error: Some(rejected),
            } if turn.request == request => {
                turn.notice = Some(rejected.message);
                turn.finished = true;
                turn.failed = true;
                None
            }
            Event::Notice { text, .. } => {
                turn.notice = Some(text);
                None
            }
            _ => None,
        };
        if let Some(update) = update {
            self.peer
                .send_notification(SessionNotification::new(self.id.clone(), update))?;
        }
        Ok(())
    }

    fn review(&mut self, permission: host::Permission) -> acp::Result<()> {
        let id = permission.id.clone();
        if self.turn.as_ref().is_some_and(|t| t.cancelled) || self.pending.contains_key(&id) {
            return Ok(());
        }
        let request = match display::permission(&self.id, &permission) {
            Ok(request) => request,
            Err(_) => {
                return self
                    .command(Command::Decide {
                        permission: id,
                        decision: Decision::Deny,
                    })
                    .map(|_| ());
            }
        };
        let response = self.peer.send_request(request);
        let key = id.clone();
        let task = self.decisions.spawn(async move {
            let allowed = matches!(response.block_task().await,
                Ok(RequestPermissionResponse { outcome: RequestPermissionOutcome::Selected(option), .. })
                    if option.option_id.0.as_ref() == "allow");
            (key, if allowed { Decision::Allow } else { Decision::Deny })
        });
        self.pending.insert(id, task);
        Ok(())
    }
}

impl Turn {
    async fn outcome(&mut self, app: &crate::application::Application) -> acp::Result<StopReason> {
        if self.cancelled {
            return Ok(StopReason::Cancelled);
        }
        // The host signals completion separately from the model stop reason.
        // Look up the agent's own final row for this exact prompt.
        if let Some(trigger) = &self.trigger {
            use roomkit::{ConversationStore, EventFilter, store::GetTimelineOptions};
            let filter = EventFilter {
                responds_to: Some(roomkit::model::EventId::new(trigger.as_str()).map_err(failed)?),
                source_channel_id: Some(app.view.agent.clone()),
                ..Default::default()
            };
            let options = GetTimelineOptions {
                event_filter: Some(filter),
                limit: 1,
                newest_first: true,
                ..Default::default()
            };
            let rows = app
                .kit
                .store()
                .get_timeline(&app.view.room, options)
                .await
                .map_err(failed)?;
            match rows
                .first()
                .and_then(|r| r.metadata.get(crate::turn_ends::END))
                .and_then(|v| v.as_str())
            {
                Some("max_rounds") => return Ok(StopReason::MaxTurnRequests),
                Some("truncated") => return Ok(StopReason::MaxTokens),
                _ => {}
            }
        }
        if self.failed {
            Err(failed(
                self.notice.as_deref().unwrap_or("The Code turn failed"),
            ))
        } else {
            Ok(StopReason::EndTurn)
        }
    }
}
