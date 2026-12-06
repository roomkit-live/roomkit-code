//! The memory an agent with a known window reads its history through: the
//! room's messages since its last compaction, whole, after the summary that
//! stands for the earlier ones; a new compaction once they pass the tier, or
//! at once when `/compact` asks outside the agent's turns.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use std::{future::Future, pin::Pin};

use roomkit::ChannelError;
use roomkit::model::Metadata;
use roomkit::model::{EventType, RoomContext, RoomEvent, RoomId};
use roomkit_ai::memory::{
    CompactOptions, SlidingWindowMemory, SummarizingMemory, SummarizingMemoryOptions,
};
use roomkit_ai::memory::{
    EstimateEventTokensOptions, MemoryProvider, MemoryResult, RetrieveOptions, TurnFootprint,
    current_turn_footprint, estimate_event_tokens,
};
use roomkit_ai::{AiMessage, AiProvider};
use serde_json::Value;

use super::history::History;
use super::{Compacted, Compactions, Compactor, WINDOW, summary, tiers};

/// Reads `agent`'s history under `ceiling` tokens, compacting it by tiers
/// with `provider`, its own model; `compactions` keeps each conversation's.
pub(crate) struct TieredMemory<P> {
    provider: P,
    rounds: SummarizingMemory<P>,
    ceiling: u64,
    agent: String,
    compactions: Arc<Compactions>,
    /// What the rest of the agent's latest turn in each room took besides
    /// its history, for a compaction outside its turns to estimate by.
    fixed: Mutex<HashMap<String, usize>>,
}

/// What a turn's request costs besides its summary: its history's events,
/// each with what the turn replays after it, the rest of the turn, and the
/// agent's latest request as its provider measured it, with what came since.
struct Measured {
    costs: Vec<usize>,
    fixed: usize,
    last: Option<usize>,
}

impl Measured {
    /// The request with `compacted`'s summary and the events from `from` on,
    /// as estimated.
    fn total(&self, compacted: Option<&Compacted>, from: usize) -> usize {
        let events: usize = self.costs.iter().skip(from).sum();
        self.fixed + summary::tokens(compacted) + events
    }

    /// The request as it stands: estimated, or as last measured when that
    /// says more. Estimates at four characters a token undercount code.
    fn now(&self, compacted: Option<&Compacted>) -> usize {
        self.total(compacted, 0).max(self.last.unwrap_or(0))
    }

    /// What the latest measured request took besides its history and what
    /// it replays, as no turn of this run measured it yet: the system prompt
    /// and the tools.
    fn fixed_measured(&self, compacted: Option<&Compacted>) -> usize {
        let history = self.total(compacted, 0).saturating_sub(self.fixed);
        self.last.unwrap_or(0).saturating_sub(history)
    }
}

impl<P: AiProvider> TieredMemory<P> {
    pub fn new(provider: P, (ceiling, agent): (u64, &str), compactions: Arc<Compactions>) -> Self
    where
        P: Clone,
    {
        let rounds = SummarizingMemory::new(
            Arc::new(SlidingWindowMemory::new(Default::default())),
            provider.clone(),
            usize::try_from(ceiling).unwrap_or(usize::MAX),
            SummarizingMemoryOptions {
                tier2_ratio: tiers::TRIGGER,
                min_events: 1,
                ..Default::default()
            },
        );
        Self {
            rounds,
            provider,
            ceiling,
            agent: agent.into(),
            compactions,
            fixed: Mutex::default(),
        }
    }

    /// What `agent`'s turn on `current` reads of `context` in `room`: the
    /// events since its last compaction after its summary, compacted anew
    /// once they pass the tier, or when `/compact` asked. A compaction
    /// running outside the turns ends first: the turn reads what it made.
    async fn read(
        &self,
        (room, agent): (&str, &str),
        current: &RoomEvent,
        context: &RoomContext,
    ) -> MemoryResult {
        let _held = self.compactions.hold(room).await;
        let compacted = self.compactions.get(room, agent);
        let mut events: Vec<RoomEvent> = context
            .recent_events
            .iter()
            .filter(|event| event.id != current.id)
            .filter(|event| compacted.as_ref().is_none_or(|c| event.index >= c.from))
            .cloned()
            .collect();
        events.sort_by_key(|event| event.index);
        let after = compacted.as_ref().map_or(0, |c| c.at);
        let footprint = current_turn_footprint().unwrap_or_else(|| TurnFootprint::new(0, 0));
        let measured = measure(&events, (agent, after), &footprint);
        crate::sync::lock(&self.fixed).insert(room.into(), measured.fixed);
        // After summaries that failed in a row, the next one waits: each
        // is a request of the history's size. A `/compact` asked meanwhile
        // stays asked.
        if self.compactions.waits(room, agent) {
            return result(compacted.as_ref(), events);
        }
        let forced = self.compactions.take_forced(room, agent);
        // The rows of the room since the summary, the agent's own included,
        // which its context reads among the room's latest.
        let rows = current
            .index
            .saturating_sub(compacted.as_ref().map_or(0, |c| c.from));
        if !forced
            && !tiers::due(measured.now(compacted.as_ref()), self.ceiling)
            && !tiers::rows_due(rows)
        {
            return result(compacted.as_ref(), events);
        }
        let read = (room, agent);
        let to = (current.index, forced);
        match self
            .compact(read, compacted.as_ref(), &mut events, &measured, to)
            .await
        {
            Some(made) => result(Some(&made), events),
            None => result(compacted.as_ref(), events),
        }
    }

    /// Compacts `events`, the history since `compacted`, up to the room's
    /// row `newest`, leaving in it the events kept whole: the latest within
    /// the tier's budget, or the fewest when `forced`. None when nothing
    /// would be summarized, or the summary failed: the history is read as it
    /// is, and a later turn tries again ([`Compactions::failed`]).
    async fn compact(
        &self,
        (room, agent): (&str, &str),
        compacted: Option<&Compacted>,
        events: &mut Vec<RoomEvent>,
        measured: &Measured,
        (newest, forced): (u64, bool),
    ) -> Option<Compacted> {
        let local_capacity = (self.provider.name()
            == crate::providers::ProviderKind::LlamaCpp.info().engine_name)
            .then_some(self.ceiling);
        let oldest = compacted.map_or(0, |c| c.from);
        let rounds = self
            .compactions
            .calls((room, agent), oldest..newest.saturating_add(1))
            .await;
        let cut = self.cut((events, agent), measured, (newest, forced), &rounds.ends);
        if cut == 0 {
            if forced {
                self.compactions.capacity_notice(
                    (room, agent),
                    "Nothing to compact yet: the conversation is too short",
                    measured.now(compacted),
                    local_capacity,
                );
            }
            return None;
        }
        let prior = compacted.map(|c| c.summary.as_str());
        // The calls of the turns the summary stands for: a cut falls on a
        // turn's start, so they come before the first event kept whole.
        let kept_from = events.get(cut).map_or(u64::MAX, |kept| kept.index);
        let count = rounds.calls.partition_point(|(i, _)| *i < kept_from);
        let read = (&events[..cut], &rounds.calls[..count], agent);
        let chars = tiers::summary_chars(self.ceiling);
        let (_running, began) = (self.compactions.running(room), Instant::now());
        let written = match summary::summarize(&self.provider, prior, read, chars).await {
            Ok(written) => written,
            Err(failure) => {
                if forced {
                    self.compactions.force(room, agent);
                }
                self.compactions
                    .failed((room, agent), &failure, local_capacity);
                return None;
            }
        };
        self.compactions.succeeded(room, agent);
        let (written, cut_short) = (written.text, written.cut);
        let newest = events.last().map_or(0, |event| event.index);
        // The messages the summary stands for, not the rows of tool calls
        // and read instructions between them.
        let summarized = events
            .drain(..cut)
            .filter(|event| event.r#type == EventType::Message)
            .count();
        let kept = events.first().map_or(0, |event| event.index);
        let mut made = self
            .made((room, agent), compacted, (written, kept, newest), measured)
            .await;
        made.summarized += summarized;
        let sizes = (measured.now(compacted), measured.total(Some(&made), cut));
        // The size after it, which its line tells, is the views' to show
        // until a turn measures the conversation again.
        let by = (self.provider.name(), self.provider.model_name());
        let left = self
            .compactions
            .estimated((room, agent), sizes.1, by, newest);
        made.estimate = Some(left.await);
        let told = (sizes, began.elapsed(), cut_short);
        self.compactions
            .record(
                (room, agent),
                (made.clone(), summarized),
                told,
                local_capacity,
            )
            .await;
        Some(made)
    }

    /// The compaction `written` makes of `agent`'s history in `room` since
    /// `compacted`, keeping whole the events from the index `kept` on, as of
    /// the newest event, `newest`: what it carries beside the summary, and
    /// the messages `compacted` summarized. It estimates nothing yet.
    async fn made(
        &self,
        (room, agent): (&str, &str),
        compacted: Option<&Compacted>,
        (written, kept, newest): (String, u64, u64),
        measured: &Measured,
    ) -> Compacted {
        Compacted {
            from: kept,
            summary: written,
            // After a relaunch, until a turn tells the project's snapshot,
            // the previous compaction's stands for it.
            snapshot: self
                .compactions
                .snapshot(room, agent)
                .or_else(|| compacted.and_then(|c| c.snapshot.clone())),
            summarized: compacted.map_or(0, |c| c.summarized),
            at: newest,
            recorded: self.compactions.recorded(room, agent).await,
            estimate: None,
            fixed: u64::try_from(measured.fixed)
                .ok()
                .filter(|fixed| *fixed > 0),
        }
    }

    /// How many of `events`, `agent`'s history up to the room's row
    /// `newest`, a compaction summarizes: the events before the latest
    /// within the tier's budget and its rows, or before the latest turn when
    /// `forced`, a turn's start the cut.
    fn cut(
        &self,
        (events, agent): (&[RoomEvent], &str),
        measured: &Measured,
        (newest, forced): (u64, bool),
        tool_ends: &[u64],
    ) -> usize {
        let written: Vec<bool> = events
            .iter()
            .map(|event| event.source.channel_id.as_str() == agent)
            .collect();
        // Whichever agent ended a turn: the history of an agent that takes
        // a conversation over holds the turns another one answered.
        let ended: Vec<bool> = events
            .iter()
            .map(|event| event.metadata.contains_key(crate::turn_ends::END))
            .collect();
        let mut after_tool = vec![false; events.len()];
        for index in tool_ends {
            if let Some(previous) = events.partition_point(|e| e.index < *index).checked_sub(1) {
                after_tool[previous] = true;
            }
        }
        let starts = tiers::turn_starts(&written, &ended, &after_tool);
        let budget = if forced {
            0
        } else {
            tiers::kept_budget(self.ceiling)
        };
        let oldest = newest.saturating_sub(tiers::kept_rows());
        let first = events.partition_point(|event| event.index < oldest);
        tiers::cut(&measured.costs, &starts, (budget, first))
    }
}

impl<P: AiProvider> Compactor for TieredMemory<P> {
    /// Compacts `events` whatever their tier, as the agent's latest turn in
    /// `room` measured the rest of its request.
    fn compact_now<'a>(
        &'a self,
        room: &'a str,
        History {
            mut events,
            replayed,
        }: History,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let agent = self.agent.as_str();
            let compacted = self.compactions.get(room, agent);
            let compacted = compacted.as_ref();
            let after = compacted.map_or(0, |c| c.at);
            let mut footprint = TurnFootprint::new(0, 0);
            footprint.replayed = replayed;
            // This launch's latest turn measured it, else the latest request
            // since the compaction, else the compaction counted it.
            let known = crate::sync::lock(&self.fixed).get(room).copied();
            let carried = compacted
                .and_then(|c| c.fixed)
                .and_then(|fixed| usize::try_from(fixed).ok());
            footprint.input_tokens = known.unwrap_or_else(|| {
                let measured =
                    measure(&events, (agent, after), &footprint).fixed_measured(compacted);
                if measured > 0 {
                    measured
                } else {
                    carried.unwrap_or(0)
                }
            });
            let measured = measure(&events, (agent, after), &footprint);
            let newest = events.last().map_or(0, |event| event.index);
            let to = (newest, true);
            self.compact((room, agent), compacted, &mut events, &measured, to)
                .await;
        })
    }
}

/// What a turn on `events`, `agent`'s history, takes: each event with what
/// the turn replays after it, the rest of the turn as `footprint` says, and
/// the agent's latest request as measured, one sent after the event at
/// `after`: the latest compaction's newest, before which a request measured
/// the history it cut.
fn measure(
    events: &[RoomEvent],
    (agent, after): (&str, u64),
    footprint: &TurnFootprint,
) -> Measured {
    let costs = costs(events, footprint);
    let latest = events.iter().rposition(|event| {
        event.index > after
            && event.source.channel_id.as_str() == agent
            && reported(event).is_some()
    });
    let last = latest.and_then(|at| tiers::measured(reported(&events[at]), &costs[at..]));
    Measured {
        costs,
        fixed: footprint.input_tokens + footprint.reply_tokens,
        last,
    }
}

/// The input of the request that wrote `event`, as its provider reported it:
/// what it sent, read from the cache or written there included.
fn reported(event: &RoomEvent) -> Option<usize> {
    let usage = event.metadata.get("ai_last_usage")?.as_object()?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let input = usage.get("input_tokens").and_then(Value::as_u64)?;
    let total = input + count("cache_read_input_tokens") + count("cache_creation_input_tokens");
    usize::try_from(total).ok()
}

/// What each of `events` costs, with what the turn replays after it.
fn costs(events: &[RoomEvent], footprint: &TurnFootprint) -> Vec<usize> {
    let own: Vec<(u64, usize)> = events
        .iter()
        .map(|event| {
            let tokens = estimate_event_tokens(event, EstimateEventTokensOptions::default());
            (event.index, tokens)
        })
        .collect();
    let replayed: Vec<(u64, usize)> = footprint
        .replayed
        .iter()
        .map(|(index, _, tokens)| (*index, *tokens))
        .collect();
    tiers::costs(&own, &replayed)
}

fn result(compacted: Option<&Compacted>, events: Vec<RoomEvent>) -> MemoryResult {
    MemoryResult {
        messages: compacted.map(summary::message).into_iter().collect(),
        events,
        ..MemoryResult::default()
    }
}

impl<P: AiProvider> MemoryProvider for TieredMemory<P> {
    fn name(&self) -> String {
        "TieredMemory".to_owned()
    }

    fn recent_events_window(&self) -> usize {
        WINDOW
    }

    fn compact<'a>(
        &'a self,
        room: &'a RoomId,
        history: &'a [AiMessage],
        usage: &'a Metadata,
        options: CompactOptions,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Vec<AiMessage>>, ChannelError>> + Send + 'a>>
    {
        self.rounds.compact(room, history, usage, options)
    }

    fn retrieve<'a>(
        &'a self,
        room_id: &'a RoomId,
        current_event: &'a RoomEvent,
        context: &'a RoomContext,
        options: RetrieveOptions,
    ) -> Pin<Box<dyn Future<Output = Result<MemoryResult, ChannelError>> + Send + 'a>> {
        Box::pin(async move {
            let agent = options
                .channel_id
                .as_ref()
                .map_or_else(String::new, ToString::to_string);
            let mut read = self
                .read((room_id.as_str(), &agent), current_event, context)
                .await;
            // Compaction cutoffs refer to durable store indices. Defer speech only
            // in the retained rows that are about to be sent to this model.
            crate::voice::history::after_coding_replies(&mut read.events, &agent);
            Ok(read)
        })
    }
}

#[cfg(test)]
mod tests;
