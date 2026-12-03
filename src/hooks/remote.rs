//! Project command hooks for a delegated turn without an attached terminal.
use super::{Context, Hooks};
use roomkit::{ToolCallEvent, model::Room};
use roomkit_hooks::Decision;

pub(crate) struct Pending {
    at: std::time::Instant,
    event: ToolCallEvent,
    context: Context,
}

impl Hooks {
    pub(crate) fn worker_post_hook(
        &self,
        event: &ToolCallEvent,
        room: &Room,
        turn: &str,
    ) -> Option<Pending> {
        let mut context = self.worker_context(room, turn).ok()?;
        context.entries.retain(|entry| {
            matches!(
                entry.event,
                super::HookEvent::PostToolUse | super::HookEvent::PostToolUseFailure
            ) && entry.group.matches(&event.name)
        });
        (!context.entries.is_empty()).then(|| Pending {
            at: std::time::Instant::now(),
            event: event.clone(),
            context,
        })
    }

    /// The wire response for a worker. The coordinator handles every refusal
    /// locally, including refusing a call whose outcome it cannot track.
    pub(crate) async fn worker_authorization(
        &self,
        pending: Option<Pending>,
        reports: bool,
        verdict: crate::permissions::Verdict,
    ) -> serde_json::Value {
        let mut refusal = (verdict.action != roomkit::model::HookAction::Allow).then(|| {
            verdict
                .reason
                .unwrap_or_else(|| "Authorization refused".into())
        });
        if let Some(mut pending) = pending {
            if refusal.is_none() && reports {
                const MAX_PENDING: usize = 128;
                let event = &pending.event;
                let mut state = self.state();
                state
                    .worker_reports
                    .retain(|_, p| p.at.elapsed() < crate::remote::REPORT_LIFETIME);
                if state.worker_reports.len() >= MAX_PENDING {
                    refusal = Some("Too many worker calls are awaiting post-tool reports".into());
                } else if !serde_json::to_vec(&(&event.tool_call_id, &event.name, &event.arguments))
                    .is_ok_and(|bytes| bytes.len() <= 256 * 1024)
                {
                    refusal =
                        Some("Worker call is too large to retain for its post-tool hook".into());
                } else {
                    let key = uuid::Uuid::new_v4().to_string();
                    pending.at = std::time::Instant::now();
                    state.worker_reports.insert(key.clone(), pending);
                    return serde_json::json!({"decision": true, "report_receipt": key});
                }
            }
            if let Some(reason) = &refusal {
                let report =
                    crate::remote::ToolOutcome::from_owner_action(&Err(reason.clone()), true);
                self.post_worker_outcome(pending, report).await;
            }
        }
        refusal.map_or(serde_json::Value::Bool(true), serde_json::Value::String)
    }

    pub(crate) async fn post_worker_outcome(
        &self,
        mut pending: Pending,
        report: crate::remote::ToolOutcome,
    ) {
        report.apply(&mut pending.event);
        self.post_tool(&pending.event, pending.context).await;
    }

    fn worker_context(&self, room: &Room, turn: &str) -> Result<Context, String> {
        let parent = room.metadata.get("parent_room_id");
        if parent.and_then(serde_json::Value::as_str).is_none() {
            return Err("Missing worker parent conversation".into());
        }
        if !self.state().catalogue.problems.is_empty() {
            return Err("Invalid hook configuration. Inspect /hooks on the coordinator.".into());
        }
        let agent = roomkit::model::ChannelId::new(crate::names::REMOTE_AGENT)
            .map_err(|e| e.to_string())?;
        Ok(self.unsubmitted(room, &agent, Some(turn)))
    }

    pub(crate) async fn before_worker_tool(
        &self,
        event: &ToolCallEvent,
        room: &Room,
        turn: &str,
    ) -> Decision {
        match self.worker_context(room, turn) {
            Ok(context) => self.pre_tool(event, context).await,
            Err(error) => Decision::Deny(error),
        }
    }

    /// Between turns RoomKit authenticates the last executor, room and channel.
    /// The receipt binds the outcome to the original call, arguments and hook configuration.
    pub(crate) async fn finish_worker_report(
        &self,
        room: &Room,
        key: &str,
        report: crate::remote::ToolOutcome,
    ) -> Result<(), String> {
        let pending = {
            let mut state = self.state();
            if !state
                .worker_reports
                .get(key)
                .is_some_and(|p| p.event.room_id.as_ref() == Some(&room.id))
            {
                return Err("Unknown tool report for this room".into());
            }
            state
                .worker_reports
                .remove(key)
                .ok_or("Missing tool report")?
        };
        if pending.at.elapsed() >= crate::remote::REPORT_LIFETIME {
            return Err("Worker tool report expired".into());
        }
        self.post_worker_outcome(pending, report).await;
        Ok(())
    }
}
