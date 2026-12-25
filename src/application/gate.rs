//! The permission gate every tool call passes: Plan's restrictions first,
//! then the command hooks, then a delegation's target, then the application's
//! policy and approval.

use std::sync::Arc;

use roomkit::model::RoomContext;
use roomkit::turns::HookOptions;
use roomkit::{HookTrigger, RoomKit, ToolCallEvent, WeakRoomKit};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui_engine::ConversationChannel;
use serde_json::Value;

use crate::delegation::{DELEGATE, SHARE_CHANNELS};
use crate::permissions::{Policy, Verdict, block};
use crate::{Result, hooks::Hooks, plans::Plans, profiles::Profiles};

mod remote;
pub(super) use remote::install as install_remote;

/// What the gate decides with.
#[derive(Clone)]
pub(super) struct Gate {
    pub policy: Policy,
    pub channel: ConversationChannel,
    pub hooks: Arc<Hooks>,
    /// Leaving Plan shows the stored plan for approval.
    pub plans: Arc<Plans>,
    /// The agents a task can be handed to, and their assembly.
    pub profiles: Arc<Profiles>,
    /// The engine, held without keeping it alive: it holds this gate.
    pub kit: WeakRoomKit<SqliteStore>,
}

pub(super) fn install(kit: &RoomKit<SqliteStore>, gate: Gate) -> Result<()> {
    kit.turn_executor().hook(
        HookTrigger::BeforeToolUse,
        move |event: ToolCallEvent, context: RoomContext| {
            let gate = gate.clone();
            async move {
                let call = gate.hooks.at_gate(&event);
                let verdict = decide(&gate, event, &context, None).await;
                call.decided();
                verdict
            }
        },
        HookOptions {
            name: "code-permissions".into(),
            fail_closed: true,
            timeout: crate::timeouts::PERMISSION_GATE,
            ..HookOptions::default()
        },
    )?;
    Ok(())
}

/// Plan refuses before any hook runs; a hook's refusal stands, and its
/// request for review reaches the approval card. A call outside a
/// conversation has no mode and no view to approve it. A delegated task's
/// room takes its conversation's mode, which its agent cannot set.
async fn decide(
    gate: &Gate,
    event: ToolCallEvent,
    context: &RoomContext,
    worker_turn: Option<&str>,
) -> Verdict {
    let Gate {
        policy,
        channel,
        hooks,
        plans,
        ..
    } = gate;
    if event.room_id.is_none() {
        return block("This tool call has no conversation to approve it in.");
    }
    policy.adopt(&context.room);
    if policy.plan_blocks(&event) {
        return policy.gate(channel, event).await;
    }
    let review = match hook_review(hooks, &event, context, worker_turn).await {
        Ok(review) => review,
        Err(refusal) => return block(refusal),
    };
    if event.name == crate::permissions::PLAN_EXIT {
        return crate::permissions::approve_exit(policy, channel, plans, event, review).await;
    }
    if let Some(refusal) = standing_refusal(gate, &event).await {
        return block(refusal);
    }
    // The verified worker reply verb can only answer its own parent's local
    // question. It checks the stored message and has no group transport.
    if worker_turn.is_some() && event.name == crate::names::SEND_MESSAGE && review.is_none() {
        return crate::permissions::allow();
    }
    let asker = policy
        .delegated(crate::permissions::room_of(&event))
        .then(|| {
            gate.profiles
                .resources
                .roster
                .label(event.channel_id.as_str())
        });
    if matches!(
        event.name.as_str(),
        crate::names::COMPUTER_ACT
            | crate::names::COMPUTER_LIST_WINDOWS
            | crate::names::COMPUTER_INSPECT_WINDOW
    ) {
        return gate
            .profiles
            .resources
            .computer
            .authorize(
                policy,
                channel,
                event,
                review,
                asker,
                gate.profiles.asking.as_ref().map(|h| h.handler()),
            )
            .await;
    }
    // A worker acts on its own checkout. Never substitute the coordinator's files.
    let local = worker_turn.is_none().then_some(&gate.profiles.resources);
    policy
        .gate_with_review(channel, event, review, asker, local)
        .await
}

/// The review the command hooks ask of the call, if any; their refusal as
/// the error.
async fn hook_review(
    hooks: &Hooks,
    event: &ToolCallEvent,
    context: &RoomContext,
    worker_turn: Option<&str>,
) -> std::result::Result<Option<String>, String> {
    let decision = match worker_turn {
        Some(id) => hooks.before_worker_tool(event, &context.room, id).await,
        None => hooks.before_tool(event, &context.room).await,
    };
    match decision {
        roomkit_hooks::Decision::Deny(reason) => Err(reason),
        roomkit_hooks::Decision::Ask(reason) => Ok(Some(reason)),
        roomkit_hooks::Decision::Continue => Ok(None),
    }
}

/// Why the call cannot run whatever the person approves, if it cannot: a
/// mode a delegated task's agent cannot set, or a task that cannot be
/// handed over.
async fn standing_refusal(gate: &Gate, event: &ToolCallEvent) -> Option<String> {
    let room = crate::permissions::room_of(event);
    if event.name == crate::permissions::PLAN_ENTER && gate.policy.delegated(room) {
        return Some(crate::permissions::NO_MODE_OF_ITS_OWN.into());
    }
    if event.name == DELEGATE {
        return delegation_refusal(gate, event).await;
    }
    None
}

/// Why a `delegate_task` call cannot hand its task over, if it cannot: a
/// channel to share, a call from a task's own agent, an agent that
/// is no other configured agent, or one that cannot run, assembled here from
/// its current settings.
async fn delegation_refusal(gate: &Gate, event: &ToolCallEvent) -> Option<String> {
    if event
        .arguments
        .get(SHARE_CHANNELS)
        .is_some_and(|shared| !shared.is_null())
    {
        return Some(
            "share_channels is not available here: the agent works on its own. Put what it needs in the task or its context.".into(),
        );
    }
    let depth = gate.policy.depth(crate::permissions::room_of(event));
    if let Some(refusal) = crate::delegation::nesting_refusal(depth) {
        return Some(refusal);
    }
    let target = event
        .arguments
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if target == crate::names::REMOTE_AGENT
        && let Err(error) = crate::remote::pool::Requirements::for_remote_task(
            event.arguments.get("context"),
            gate.profiles.executors.active().is_some(),
        )
    {
        return Some(error);
    }
    let caller = event.channel_id.as_str();
    if let Some(refusal) = gate.profiles.resources.roster.refusal(caller, target) {
        return Some(refusal);
    }
    // Assembled again, an agent already working on a task would lose the loop
    // a message to it is handed to: an edit applies to its next task.
    if gate.profiles.resources.tasks.agent_running(target) {
        return None;
    }
    let kit = gate.kit.upgrade()?;
    let prepared = gate.profiles.prepare_target(&kit, target).await;
    prepared
        .err()
        .map(|error| format!("Agent {target} cannot work on a task: {error}"))
}
