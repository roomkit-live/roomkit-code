//! The model's requests to change mode: entering Plan, and leaving it for Ask
//! once the user approved a written plan. Leaving has its own card, which
//! shows the stored plan, never a text the model supplied; the gate then pins
//! the plan and revision shown, and the tool refuses one that changed since.
//! Entering uses the gate's ordinary card, and runs at once in Yolo like any
//! selected tool. Only the user chooses Yolo.

use std::sync::Arc;

use roomkit::ToolCallEvent;
use roomkit::model::Metadata;
use roomkit_ai::Tool;
use roomkit_tools_coding_agent::modes::{self, ModeHost};
use roomkit_tools_plans::{Plan, PlanScope, StepStatus};
use roomkit_tui::protocol::Decision;
use roomkit_tui_engine::{ConversationChannel, PermissionRequest};
use serde_json::json;

use super::{Mode, Policy, Verdict, block, room_of};
use crate::plans::Plans;

pub(crate) use roomkit_tools_coding_agent::modes::{ENTER, EXIT};

/// The mode tools, available to an agent that can write plans.
#[derive(Clone)]
pub(crate) struct ModeTools {
    policy: Policy,
    plans: Arc<Plans>,
}

impl std::fmt::Debug for ModeTools {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ModeTools")
    }
}

impl ModeTools {
    pub fn new(policy: Policy, plans: Arc<Plans>) -> Self {
        Self { policy, plans }
    }

    /// Both mode tools, each serving its own calls.
    pub fn tools(&self) -> [Arc<dyn Tool>; 2] {
        modes::tools(self.clone())
    }
}
impl ModeHost for ModeTools {
    fn enter(&self, room: &str) {
        self.policy.apply(room, Mode::Plan);
    }
    fn exit(&self, room: &str) {
        self.policy.apply(room, Mode::Ask);
    }
    async fn plan(&self, scope: &PlanScope, id: &str) -> Result<Plan, String> {
        self.plans
            .plan(scope, Some(id))
            .await
            .map_err(|error| error.to_string())
    }
}

/// The approval of `plan_mode_exit`: only in Plan, for a stored plan shown
/// whole, a hook's reason first when one asked for review. Approved, the
/// call goes on pinned to the plan and revision shown.
pub(crate) async fn approve_exit(
    policy: &Policy,
    channel: &ConversationChannel,
    plans: &Plans,
    event: ToolCallEvent,
    review: Option<String>,
) -> Verdict {
    let room = room_of(&event);
    if policy.mode(room) != Mode::Plan {
        return block("plan_mode_exit applies in Plan mode only; the mode is unchanged.");
    }
    if policy.delegated(room) {
        return block(super::DELEGATED);
    }
    let plan = match shown_plan(plans, &event).await {
        Ok(plan) => plan,
        Err(refusal) => return block(refusal),
    };
    let header = review.as_deref().map(super::card::hook_header);
    let detail = format!("{}{}", header.as_deref().unwrap_or_default(), render(&plan));
    let request = PermissionRequest::new(
        "Approve this plan and implement it in Ask mode?",
        detail,
        crate::timeouts::APPROVAL,
    )
    .with_summary(format!("{EXIT} · {}", plan.title));
    let mut request = policy.answered_in_conversation(&event, request);
    super::card::explain(&mut request, &event, header.as_deref(), policy.terminal);
    match channel.ask_tool_permission(&event, request).await {
        Decision::Allow if policy.mode(room) == Mode::Plan => pinned(event, &plan),
        Decision::Allow => {
            block("The mode changed while approval was pending; the plan was not approved.")
        }
        _ => block(
            "The plan was not approved (refused, expired or view disconnected): stay in Plan, refine the plan if the user asks, and ask again.",
        ),
    }
}

/// The plan the card shows: the one named, or the conversation's only one.
async fn shown_plan(plans: &Plans, event: &ToolCallEvent) -> Result<Plan, String> {
    let id = event
        .arguments
        .get("plan_id")
        .and_then(serde_json::Value::as_str);
    let scope = PlanScope {
        room_id: room_of(event).to_owned(),
        caller_id: event.channel_id.to_string(),
    };
    plans
        .plan(&scope, id)
        .await
        .map_err(|error| error.to_string())
}

/// The call, its arguments pinned to the plan and revision the user approved.
fn pinned(mut event: ToolCallEvent, plan: &Plan) -> Verdict {
    let mut arguments = Metadata::new();
    arguments.insert("plan_id".into(), json!(plan.plan_id));
    arguments.insert("revision".into(), json!(plan.revision));
    event.arguments = arguments;
    roomkit::model::HookResult::modify(event, Default::default())
}

/// A plan as the user approves it: title, objective, then numbered steps.
fn render(plan: &Plan) -> String {
    let mut text = format!("Plan · {}\n\n{}\n", plan.title, plan.objective);
    for (index, step) in plan.steps.iter().enumerate() {
        let status = match step.status {
            StepStatus::Pending => "",
            StepStatus::InProgress => " (in progress)",
            StepStatus::Completed => " (completed)",
            StepStatus::Blocked => " (blocked)",
            StepStatus::Cancelled => " (cancelled)",
        };
        text.push_str(&format!("\n{}. {}{status}", index + 1, step.description));
    }
    text
}
