//! Measure actual handlers, after admission. Announced calls may be queued
//! behind a write or waiting for approval. Neither is a running tool.
use super::Diagnostics;
use crate::sync::lock;
use roomkit::model::{HookResult, Metadata};
use roomkit::{HookExecution, HookTrigger, RoomKit, current_turn_id};
use roomkit_ai::{
    AiResponseEvent, AiTool, Tool, ToolFuture, ToolHandler, ToolRoundEvent, current_tool_call,
};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::{
    SidebarAction, SidebarContent, SidebarEntry, SidebarSection, SidebarTone,
};
use roomkit_tui_engine::SessionConfig;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;

type Seat = (String, String);

#[derive(Default)]
pub(crate) struct Performance {
    turns: Mutex<HashMap<Seat, Turn>>,
    pub changes: watch::Sender<()>,
}

#[derive(Default)]
struct Turn {
    id: Option<String>,
    batch: Option<Batch>,
    last_parallel: Option<(usize, Duration)>,
    totals: Totals,
}

#[derive(Default, Clone, Copy)]
struct Totals {
    work: Duration,
    wait: Duration,
    peak: usize,
    calls: usize,
}

struct Batch {
    first: Instant,
    last: Instant,
    active: usize,
    waiting: usize,
    totals: Totals,
}

impl Batch {
    fn new(now: Instant) -> Self {
        Self {
            first: now,
            last: now,
            active: 0,
            waiting: 0,
            totals: Totals::default(),
        }
    }

    /// Count each interval once. Waiting costs time on its own only when
    /// every active handler is a process read that requested a wait.
    fn advance(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.last);
        if self.active > self.waiting {
            self.totals.work += elapsed;
        } else if self.waiting != 0 {
            self.totals.wait += elapsed;
        }
        self.last = now;
    }

    fn begin(&mut self, now: Instant, waiting: bool) {
        self.advance(now);
        self.active += 1;
        self.waiting += usize::from(waiting);
        self.totals.peak = self.totals.peak.max(self.active);
        self.totals.calls += 1;
    }

    fn end(&mut self, now: Instant, waiting: bool) {
        self.advance(now);
        self.active -= 1;
        self.waiting -= usize::from(waiting);
    }
}

impl Turn {
    fn finish_batch(&mut self) -> Option<Batch> {
        let batch = self.batch.take()?;
        let totals = batch.totals;
        self.totals.work += totals.work;
        self.totals.wait += totals.wait;
        self.totals.calls += totals.calls;
        self.totals.peak = self.totals.peak.max(totals.peak);
        if totals.peak > 1 {
            self.last_parallel = Some((totals.peak, batch.last.duration_since(batch.first)));
        }
        Some(batch)
    }
}

/// Release even on timeout, cancellation or a dropped model turn.
struct Active {
    performance: Arc<Performance>,
    seat: Seat,
    turn: Option<String>,
    waiting: bool,
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut turns = lock(&self.performance.turns);
        if let Some(turn) = turns.get_mut(&self.seat)
            && turn.id == self.turn
            && let Some(batch) = &mut turn.batch
        {
            batch.end(Instant::now(), self.waiting);
            if batch.totals.peak > 1 {
                self.performance.changes.send_replace(());
            }
        }
    }
}

impl Performance {
    fn enter(self: &Arc<Self>, name: &str, args: &Metadata) -> Option<Active> {
        let call = current_tool_call()?;
        let seat = (call.room_id?.to_string(), call.channel_id?.to_string());
        let id = current_turn_id();
        let waiting = name == "process_read"
            && args
                .get("wait_ms")
                .and_then(|v| v.as_u64())
                .is_some_and(|n| n > 0);
        let mut turns = lock(&self.turns);
        let turn = turns.entry(seat.clone()).or_default();
        if turn.id != id {
            *turn = Turn {
                id: id.clone(),
                ..Turn::default()
            };
        }
        let now = Instant::now();
        let batch = turn.batch.get_or_insert_with(|| Batch::new(now));
        batch.begin(now, waiting);
        if batch.active > 1 {
            self.changes.send_replace(());
        }
        Some(Active {
            performance: self.clone(),
            seat,
            turn: id,
            waiting,
        })
    }

    pub fn wrap(self: &Arc<Self>, name: String, tool: Arc<dyn Tool>) -> Arc<dyn Tool> {
        Arc::new(Measured {
            name,
            tool,
            performance: self.clone(),
        })
    }

    pub fn wrap_mcp(self: &Arc<Self>, service: ToolHandler) -> ToolHandler {
        let performance = self.clone();
        ToolHandler::new(move |name, args| {
            let (performance, service) = (performance.clone(), service.clone());
            async move {
                let _active = name
                    .starts_with("mcp__")
                    .then(|| performance.enter(&name, &args));
                service.call(name, args).await
            }
        })
    }

    fn round(&self, event: &ToolRoundEvent, log: &Diagnostics) {
        let Some(room) = &event.room_id else { return };
        let seat = (room.to_string(), event.channel_id.to_string());
        let batch = lock(&self.turns)
            .get_mut(&seat)
            .and_then(Turn::finish_batch);
        let Some(batch) = batch else { return };
        let elapsed = batch.last.duration_since(batch.first);
        let totals = batch.totals;
        if totals.peak > 1 {
            self.changes.send_replace(());
        }
        log.observe("tool_round_timing", json!({
            "room": room.as_str(), "agent": event.channel_id.as_str(), "round": event.round_index,
            "handlers": totals.calls, "peak_tools": totals.peak, "batch_ms": elapsed.as_millis(),
            "tool_active_ms": totals.work.as_millis(), "process_wait_ms": totals.wait.as_millis()
        }), None);
    }

    fn response(&self, event: &AiResponseEvent, log: &Diagnostics) {
        let Some(room) = &event.room_id else { return };
        let seat = (room.to_string(), event.channel_id.to_string());
        let mut turns = lock(&self.turns);
        let mut totals = Totals::default();
        if let Some(turn) = turns
            .get_mut(&seat)
            .filter(|turn| turn.id == current_turn_id())
        {
            turn.finish_batch();
            totals = std::mem::take(&mut turn.totals);
        }
        drop(turns);
        log.observe("turn_timing", json!({
            "room": room.as_str(), "agent": event.channel_id.as_str(), "turn_ms": event.latency_ms,
            "generation_ms": event.generation_ms, "handlers": totals.calls, "peak_tools": totals.peak,
            "tool_active_ms": totals.work.as_millis(), "process_wait_ms": totals.wait.as_millis()
        }), None);
    }

    pub fn install(
        self: &Arc<Self>,
        kit: &RoomKit<SqliteStore>,
        log: Arc<Diagnostics>,
    ) -> crate::Result<()> {
        let (rounds, records) = (self.clone(), log.clone());
        let executor = kit.turn_executor();
        executor.hook(
            HookTrigger::AfterToolRound,
            move |event: ToolRoundEvent, _| {
                rounds.round(&event, &records);
                async { HookResult::<ToolRoundEvent>::allow(Default::default()) }
            },
            roomkit::turns::HookOptions {
                name: "code-round-timing".into(),
                execution: HookExecution::Sync,
                ..Default::default()
            },
        )?;
        let turns = self.clone();
        executor.hook(
            HookTrigger::OnAiResponse,
            move |event: AiResponseEvent, _| {
                turns.response(&event, &log);
                async {}
            },
            roomkit::turns::HookOptions {
                name: "code-turn-timing".into(),
                execution: HookExecution::Async,
                ..Default::default()
            },
        )?;
        Ok(())
    }

    pub fn sidebar(&self, view: &SessionConfig) -> Option<SidebarSection> {
        let turns = lock(&self.turns);
        let turn = turns.get(&(view.room.to_string(), view.agent.to_string()))?;
        let active = turn.batch.as_ref().map_or(0, |batch| batch.active);
        let entry = if active > 1 {
            SidebarEntry::new(format!("{active} running in parallel"))
                .with_tone(SidebarTone::Accent)
        } else {
            let (peak, duration) = turn.last_parallel?;
            SidebarEntry::new(format!("Peak {peak} in parallel"))
                .with_detail(format!("Last parallel batch · {} ms", duration.as_millis()))
        };
        let action = SidebarAction::new("diagnostics", "");
        Some(
            SidebarSection::new(
                "Tools",
                SidebarContent::Entries {
                    entries: vec![entry.with_action(action.clone())],
                },
            )
            .with_action(action),
        )
    }
}

struct Measured {
    name: String,
    tool: Arc<dyn Tool>,
    performance: Arc<Performance>,
}

impl Tool for Measured {
    fn definition(&self) -> AiTool {
        self.tool.definition()
    }

    fn handler(&self, name: String, args: Metadata) -> ToolFuture {
        // A composed handler probes each tool until one serves the name.
        if name != self.name {
            return self.tool.handler(name, args);
        }
        let (performance, tool) = (self.performance.clone(), self.tool.clone());
        Box::pin(async move {
            let _active = performance.enter(&name, &args);
            tool.handler(name, args).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlaps_count_once_and_only_uncovered_process_wait_is_charged() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut batch = Batch::new(start);
        batch.begin(at(0), true);
        batch.begin(at(1), false);
        batch.begin(at(2), false);
        batch.end(at(3), false);
        batch.end(at(4), false);
        batch.end(at(5), true);
        batch.begin(at(7), false);
        batch.end(at(8), false);
        assert_eq!(batch.totals.work, Duration::from_secs(4));
        assert_eq!(batch.totals.wait, Duration::from_secs(2));
        assert_eq!(batch.totals.peak, 3);
        assert_eq!(batch.totals.calls, 4);
        assert_eq!(
            batch.last.duration_since(batch.first),
            Duration::from_secs(8)
        );
    }
}
