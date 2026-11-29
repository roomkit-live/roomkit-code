//! The turns no view submitted, as the command hooks hear them: the engine
//! opens one by itself when a background process ends, an agent is handed
//! a task or a task's result comes back. No view's lifecycle reports such
//! a turn, so the engine's own hooks do: it starts as the engine is about
//! to generate for it, and ends as the engine reports its response, or the
//! error it failed on.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use roomkit::model::{ChannelId, HookResult, Room, RoomContext, RoomEvent};
use roomkit::{HookExecution, HookTrigger, ToolCallEvent, current_turn_id};
use roomkit_ai::{AiGenerationEvent, AiResponseEvent, GenerationPurpose};
use roomkit_hooks::{Decision, Event as HookEvent};
use roomkit_tui_engine::SessionConfig;
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;

use super::{CONFIGURATION_ERRORS, Context, Hooks, Key, Turn};

type Kit = roomkit::RoomKit<roomkit_providers_sqlite::SqliteStore>;

/// A room and one of its agents: the engine runs one turn at a time for
/// them.
pub(super) type Seat = (String, String);

/// A turn the engine opened, as the hooks hold it for its seat.
pub(super) struct Held {
    /// Where it stands among the turns the hooks hold.
    key: Key,
    /// The engine's own name for it, which it reports a response under.
    turn: Option<String>,
}

/// What names the turn whose end is told.
pub(super) enum Ended<'a> {
    /// The turn the engine runs as it reports a response, when it names it.
    Responding(Option<&'a str>),
    /// The turn that answered this event, and failed.
    Answering(&'a str),
    /// Whatever turn the seat holds: it runs no more.
    Over,
}

impl Held {
    fn is(&self, ended: &Ended<'_>) -> bool {
        match ended {
            Ended::Responding(Some(turn)) => self.turn.as_deref().is_none_or(|held| held == *turn),
            Ended::Answering(event) => self.key.2 == *event,
            Ended::Responding(None) | Ended::Over => true,
        }
    }
}

/// How a turn whose loop ended for `reason` ended for the hooks, in the
/// words of a view's turn: one that answered or stopped at a limit
/// completed.
fn outcome(reason: Option<&str>) -> &'static str {
    match reason {
        Some("cancelled") => "cancelled",
        Some("error") => "failed",
        _ => "completed",
    }
}

/// The view a turn of `agent` in `room` has when no view submitted it. A
/// delegated task's room belongs to its conversation's session, as a view
/// moved into it does.
fn view(room: &Room, agent: &ChannelId) -> SessionConfig {
    let mut view = SessionConfig::new(room.id.clone(), agent.clone(), crate::names::PERSON);
    view.group = room
        .metadata
        .get("parent_room_id")
        .and_then(serde_json::Value::as_str)
        .map(Into::into);
    view
}

/// Whether a view submitted the turn that answers `trigger`: the person
/// wrote it, or asked for the turn, where the engine writes as itself what
/// it opens a turn for.
fn submitted(trigger: &RoomEvent) -> bool {
    let author = trigger.source.participant_id.as_ref();
    author.is_some_and(|author| author.as_str() == crate::names::PERSON)
}

fn options(name: &str, execution: HookExecution) -> roomkit::turns::HookOptions {
    roomkit::turns::HookOptions {
        execution,
        name: name.into(),
        timeout: crate::timeouts::HOOKS,
        ..roomkit::turns::HookOptions::default()
    }
}

impl Hooks {
    /// The context of `agent`'s calls in `room` under the engine's turn
    /// `turn`, when no turn the hooks hold covers them.
    pub(super) fn unsubmitted(
        &self,
        room: &Room,
        agent: &ChannelId,
        turn: Option<&str>,
    ) -> Context {
        self.context(&self.session(&view(room, agent)), agent.as_str(), turn)
    }

    /// Hears `kit` start and end the turns it opens by itself. The engine
    /// waits for a start, which comes before the turn's first request; it
    /// reports an end on a task of its own.
    pub(super) fn hear_engine_turns(self: &Arc<Self>, kit: &Kit) -> crate::Result<()> {
        self.hear_engine_failures(kit)?;
        let hooks = self.clone();
        kit.turn_executor().hook(
            HookTrigger::BeforeAiGeneration,
            move |event: AiGenerationEvent, context: RoomContext| {
                let hooks = hooks.clone();
                async move {
                    hooks.engine_turn_started(&event, &context.room).await;
                    HookResult::<AiGenerationEvent>::allow(Default::default())
                }
            },
            options("code-command-hook-turn-starts", HookExecution::Sync),
        )?;
        let hooks = self.clone();
        kit.turn_executor().hook(
            HookTrigger::OnAiResponse,
            move |event: AiResponseEvent, _| {
                let room = event.room_id.as_ref().map(ToString::to_string);
                let seat = room.map(|room| (room, event.channel_id.to_string()));
                let how = outcome(event.loop_end_reason.as_deref());
                // A view's turn reports its response here too, under its own name.
                let turn = current_turn_id();
                let ended = Ended::Responding(turn.as_deref());
                wait(seat.and_then(|seat| hooks.engine_turn_ended(&seat, &ended, how)))
            },
            options("code-command-hook-turn-ends", HookExecution::Async),
        )?;
        Ok(())
    }

    /// Hears `kit` tell the two ends a turn reports no response of: the
    /// error it failed on, which names the event it answered, and the end
    /// of a delegated task, whose turn a cancellation cuts without a word.
    fn hear_engine_failures(self: &Arc<Self>, kit: &Kit) -> crate::Result<()> {
        let observer = |name: &str| roomkit::HookOptions {
            execution: HookExecution::Async,
            name: name.into(),
            timeout: crate::timeouts::HOOKS,
            ..roomkit::HookOptions::default()
        };
        let hooks = self.clone();
        kit.hook(
            HookTrigger::OnError,
            move |event: RoomEvent, _| {
                let room = event.room_id.to_string();
                let seat = (room, event.source.channel_id.to_string());
                let answers = event.responds_to.as_ref().map(ToString::to_string);
                let ending = answers.and_then(|answers| {
                    hooks.engine_turn_ended(&seat, &Ended::Answering(&answers), "failed")
                });
                wait(ending)
            },
            observer("code-command-hook-turn-failures"),
        )?;
        let hooks = self.clone();
        kit.hook(
            HookTrigger::OnTaskCompleted,
            move |event: RoomEvent, _| {
                let told = |key: &str| event.metadata.get(key).and_then(Value::as_str);
                let seat = told("child_room_id").zip(told("agent_id"));
                let seat = seat.map(|(room, agent)| (room.to_owned(), agent.to_owned()));
                let cancelled = told("task_status") == Some("cancelled");
                let ending = seat
                    .filter(|_| cancelled)
                    .and_then(|seat| hooks.engine_turn_ended(&seat, &Ended::Over, "cancelled"));
                wait(ending)
            },
            observer("code-command-hook-task-ends"),
        )?;
        Ok(())
    }

    /// The engine is about to generate for the turn `event` describes, in
    /// `room`. One no view submitted starts for the hooks here; a view's
    /// turn, which answers the person, starts as its view reports it. No
    /// turn starts while the hook configuration does not read: its calls
    /// are refused.
    async fn engine_turn_started(self: &Arc<Self>, event: &AiGenerationEvent, room: &Room) {
        let answers = event
            .trigger
            .as_ref()
            .filter(|trigger| event.purpose == GenerationPurpose::Answer && !submitted(trigger));
        let Some(answers) = answers else {
            return;
        };
        if self.closing.load(Ordering::Acquire) || !self.state().catalogue.problems.is_empty() {
            return;
        }
        let agent = &event.channel_id;
        let seat = (room.id.to_string(), agent.to_string());
        // An earlier turn the engine reported no end of, as one cut before
        // its first round.
        let untold = self.engine_turn_ended(&seat, &Ended::Over, "cancelled");
        let session = self.session(&view(room, agent));
        let turn = current_turn_id();
        let context = self.context(&session, agent.as_str(), turn.as_deref());
        // Held before anything is waited for: should the engine cut this
        // start short, the turn is known when its end is told.
        let held = self.hold_engine_turn(seat.clone(), (answers.id.as_str(), turn), context);
        wait(untold).await;
        self.seat_settled(&seat).await;
        self.open_session(&session, agent.as_str()).await;
        if self.begin(&held) {
            self.dispatch(HookEvent::TurnStart, "", &held.context).await;
        }
    }

    /// Holds the turn of `seat` that answers the event `answers`, which the
    /// engine names `turn`. It has not begun: [`Self::begin`] says when it
    /// does, and its calls then find it as they find a view's turn.
    pub(super) fn hold_engine_turn(
        &self,
        seat: Seat,
        (answers, turn): (&str, Option<String>),
        context: Context,
    ) -> Arc<Turn> {
        let key: Key = (seat.0.clone(), seat.1.clone(), answers.to_owned());
        let held = Arc::new(Turn {
            context,
            begun: AtomicU64::new(0),
            ending: AtomicBool::new(false),
            posts: TaskTracker::new(),
        });
        let mut state = self.state();
        state.turns.insert(key.clone(), held.clone());
        state.engine_turns.insert(seat, Held { key, turn });
        held
    }

    /// Begins `turn` for the hooks, unless its end was told while it waited
    /// to start, as when its task is stopped meanwhile: it then starts for
    /// no hook, as it ended for none.
    fn begin(&self, turn: &Turn) -> bool {
        // Under the lock an end is told under: the one or the other first.
        let _state = self.state();
        if turn.ending.load(Ordering::Acquire) {
            return false;
        }
        let order = self.begun.fetch_add(1, Ordering::AcqRel) + 1;
        turn.begun.store(order, Ordering::Release);
        true
    }

    /// Waits until the earlier turns of `seat` ended for the hooks: their
    /// `TurnEnd` runs on a task of its own, and a turn starts once the one
    /// before it ended.
    async fn seat_settled(&self, seat: &Seat) {
        let mut changed = self.changes.subscribe();
        let ending = |hooks: &Self| {
            let state = hooks.state();
            let of_the_seat = state
                .turns
                .iter()
                .filter(|((room, agent, _), _)| *room == seat.0 && *agent == seat.1);
            of_the_seat
                .filter(|(_, turn)| turn.ending.load(Ordering::Acquire))
                .count()
        };
        while ending(self) > 0 && changed.changed().await.is_ok() {}
    }

    /// Ends the turn the engine opened for `seat`, with `outcome`, when it
    /// is the one `ended` names. It is taken and marked as ending at once;
    /// its `TurnEnd` hooks, if it began, then run on a task of their own,
    /// which no caller's deadline cuts.
    pub(super) fn engine_turn_ended(
        self: &Arc<Self>,
        seat: &Seat,
        ended: &Ended<'_>,
        outcome: &'static str,
    ) -> Option<JoinHandle<()>> {
        let (key, turn) = {
            let mut state = self.state();
            if !state.engine_turns.get(seat)?.is(ended) {
                return None;
            }
            let key = state.engine_turns.remove(seat)?.key;
            let turn = state.turns.get(&key).cloned()?;
            turn.ending.store(true, Ordering::Release);
            (key, turn)
        };
        let hooks = self.clone();
        Some(self.background.spawn(async move {
            hooks.run_turn_end(&turn, outcome).await;
            hooks.forget_engine_turn(&key, &turn);
            hooks.changes.send_replace(());
        }))
    }

    /// Stops holding `turn`, kept under `key`, unless a later turn that
    /// answers the same event took its place there.
    fn forget_engine_turn(&self, key: &Key, turn: &Arc<Turn>) {
        let mut state = self.state();
        if state
            .turns
            .get(key)
            .is_some_and(|held| Arc::ptr_eq(held, turn))
        {
            state.turns.remove(key);
        }
    }

    /// Ends, as cancelled, the turns the engine opened and reported no end
    /// of: asked once the engine closed, when none runs any more. Their
    /// hooks run together, and the close waits for them as for any turn
    /// that is ending.
    pub(super) fn end_engine_turns(self: &Arc<Self>) {
        let seats: Vec<Seat> = self.state().engine_turns.keys().cloned().collect();
        for seat in seats {
            self.engine_turn_ended(&seat, &Ended::Over, "cancelled");
        }
    }

    /// The PreToolUse hooks of a call no turn the hooks hold covers, in
    /// `room`. A configuration that does not read refuses it, as it refuses
    /// a view's turn; without a hook to run, the call makes no context.
    pub(super) async fn before_unsubmitted_tool(
        &self,
        event: &ToolCallEvent,
        room: &Room,
    ) -> Decision {
        let (unread, hooked) = {
            let state = self.state();
            let selected = state.catalogue.selected();
            let hooked = selected
                .iter()
                .any(|entry| entry.event == HookEvent::PreToolUse);
            (!state.catalogue.problems.is_empty(), hooked)
        };
        if unread {
            return Decision::Deny(CONFIGURATION_ERRORS.into());
        }
        if !hooked {
            return Decision::Continue;
        }
        let turn = current_turn_id();
        let context = self.unsubmitted(room, &event.channel_id, turn.as_deref());
        self.pre_tool(event, context).await
    }
}

/// Waits for `ending`, the end of a turn under way, if there is one.
async fn wait(ending: Option<JoinHandle<()>>) {
    if let Some(ending) = ending {
        let _ = ending.await;
    }
}
