//! The outcomes a turn's calls owe its hooks.
//!
//! The engine tells how a call ended on a task of its own, which reads the
//! room first. A slow read lets the turn's last answer overtake it, so a call
//! is owed from the gate on, not from its report.
use std::future::Future;
use std::sync::{Arc, Mutex};

use roomkit::ToolCallEvent;
use tokio::task::JoinHandle;
use tokio_util::task::{TaskTracker, task_tracker::TaskTrackerToken};

use super::{HookEvent, Hooks, Turn};
use crate::sync::lock;

#[derive(Default)]
pub(super) struct Outcomes {
    /// The calls past the gate whose end the engine has yet to report. A
    /// model may name two of them alike.
    owed: Mutex<Vec<(String, TaskTrackerToken)>>,
    /// Counts `owed`.
    reports: TaskTracker,
    /// The hooks running on the ends it reported.
    hooks: TaskTracker,
}

impl Outcomes {
    pub(super) fn owes(&self, call: &str) -> bool {
        lock(&self.owed).iter().any(|(owed, _)| owed == call)
    }

    /// The engine reported how `call` ended: runs `hook` on it.
    pub(super) fn reported(
        &self,
        call: &str,
        hook: impl Future<Output = ()> + Send + 'static,
    ) -> JoinHandle<()> {
        // Counted there before it is no longer owed here.
        let running = self.hooks.spawn(hook);
        let mut owed = lock(&self.owed);
        if let Some(position) = owed.iter().position(|(owed, _)| owed == call) {
            drop(owed.remove(position));
        }
        running
    }

    /// Waits for the hooks of every call: those whose end is reported before
    /// `limit`. Returns how many it gave up on.
    pub(super) async fn settled(&self, limit: impl Future<Output = ()>) -> usize {
        self.reports.close();
        tokio::select! {
            () = self.reports.wait() => {}
            () = limit => {}
        }
        let missing = lock(&self.owed).len();
        self.hooks.close();
        self.hooks.wait().await;
        missing
    }
}

/// A call at the gate, and the turn it was made in.
pub(crate) struct AtGate(Option<(Arc<Turn>, String)>);

impl AtGate {
    /// The gate decided: whatever it said, the engine now reports how the
    /// call ends. One cut before that has no outcome to wait for.
    pub(crate) fn decided(self) {
        if let Some((turn, call)) = self.0 {
            let token = turn.outcomes.reports.token();
            lock(&turn.outcomes.owed).push((call, token));
        }
    }
}

impl Hooks {
    /// The call `event` tells of, as it comes to the gate. Its outcome is
    /// owed to no turn without a hook to run on it.
    pub(crate) fn at_gate(&self, event: &ToolCallEvent) -> AtGate {
        let hooked = |turn: &Arc<Turn>| {
            turn.context.entries.iter().any(|entry| {
                matches!(
                    entry.event,
                    HookEvent::PostToolUse | HookEvent::PostToolUseFailure
                )
            })
        };
        let turn = self.tool_turn(event).filter(hooked);
        AtGate(turn.map(|turn| (turn, event.tool_call_id.clone())))
    }
}
