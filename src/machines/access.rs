//! Choose the machine at the same point the human approves the observation.
use super::{Connection, Machines, Target};
use crate::permissions::{Mode, Policy, Verdict, block, room_of};
use roomkit::{
    ToolCallEvent,
    human_input::{CreateOptions, HumanInputHandler, WaitOptions},
};
use roomkit_tui::protocol::{Decision, QuestionItem, QuestionOption};
use roomkit_tui_engine::ConversationChannel;
use serde_json::json;

pub(crate) const PICK: &str = "roomkit_desktop_access";

impl Machines {
    pub(crate) async fn authorize(
        &self,
        policy: &Policy,
        channel: &ConversationChannel,
        event: ToolCallEvent,
        review: Option<String>,
        asker: Option<String>,
        input: Option<&HumanInputHandler>,
    ) -> Verdict {
        let room = room_of(&event);
        let Some((conversation, depth)) = policy.conversation(room) else {
            return block("Could not identify the conversation for desktop access.");
        };
        let scope = (conversation, event.channel_id.to_string());
        let selection = crate::sync::lock(&self.grants)
            .entry(scope.clone())
            .or_insert_with(|| super::Selection {
                generation: uuid::Uuid::new_v4(),
                ..Default::default()
            })
            .clone();
        let generation = selection.generation;
        let grant = selection.target;
        let first = grant.is_none();
        let target = if let Some(grant) = grant {
            Some(grant)
        } else if self.launch.explicit || self.unattended {
            // A legacy --config names the desktop for this launch. An unattended
            // launch never gains access to a machine merely because it was saved.
            Some(self.launch_target())
        } else {
            let targets = match self.targets() {
                Ok(t) => t,
                Err(e) => return block(e),
            };
            if targets.len() == 1 {
                targets.into_iter().next()
            } else {
                if depth > 0 {
                    return block(
                        "Select a desktop for this agent in the parent conversation’s /machines menu before delegating.",
                    );
                }
                let Some(input) = input else {
                    return block("Select a desktop in /machines or launch with --config <file>.");
                };
                match choose(input, &event, targets).await {
                    Ok(target) => Some(target),
                    Err(e) => return block(e),
                }
            }
        };
        let Some(target) = target else {
            return block("Choose a desktop in /machines.");
        };
        let must_ask = policy.mode(room) != Mode::Yolo
            || review.is_some()
            || (first && !self.launch.explicit && !self.unattended);
        if must_ask {
            let purpose = if event.name == crate::names::COMPUTER_ACT {
                "Desktop input · applies the shown action to the window"
            } else {
                "Desktop observation · shares window titles, accessibility text or requested pixels"
            };
            let label = format!("{purpose} on {} by {}", target.label, event.channel_id);
            let mut card = match policy.card(&event, &label, review, asker, None) {
                Ok(card) => card,
                Err(e) => return block(e),
            };
            card.title = if event.name == crate::names::COMPUTER_ACT
                && event
                    .arguments
                    .get("delivery_mode")
                    .and_then(serde_json::Value::as_str)
                    == Some("foreground")
            {
                format!(
                    "Allow {} to bring a window to the foreground on {}?",
                    event.name, target.label
                )
            } else {
                format!("Allow {} on {}?", event.name, target.label)
            };
            if event.name == crate::names::COMPUTER_ACT
                && let Some(observe @ ("tree" | "screenshot")) = event
                    .arguments
                    .get("observe")
                    .and_then(serde_json::Value::as_str)
            {
                card.title = format!(
                    "{} and return the window {observe}?",
                    card.title.trim_end_matches('?')
                );
            }
            card.summary = Some(format!("{} · {}", event.name, target.label));
            if channel.ask_tool_permission(&event, card).await != Decision::Allow {
                return block(
                    "Desktop access was declined or the request expired. Ask the user before trying again.",
                );
            }
        }
        self.bind(policy, scope, event, target, generation)
    }

    fn bind(
        &self,
        policy: &Policy,
        scope: super::Scope,
        event: ToolCallEvent,
        target: Target,
        generation: uuid::Uuid,
    ) -> Verdict {
        if policy.plan_blocks(&event) {
            return block("The conversation entered Plan mode. Desktop input was declined.");
        }
        if let Err(e) = self.valid(&target) {
            return block(e);
        }
        let mut grants = crate::sync::lock(&self.grants);
        let Some(selection) = grants.get_mut(&scope) else {
            return block("The desktop selection expired.");
        };
        if selection.generation != generation
            || selection.target.as_ref().is_some_and(|t| t.id != target.id)
        {
            return block(
                "The desktop selection changed while approval was pending. Request access again.",
            );
        }
        let mut tickets = crate::sync::lock(&self.tickets);
        // A cancelled call may never enter the tool handler.
        tickets.retain(|_, ticket| ticket.created.elapsed() < crate::timeouts::APPROVAL);
        let key = (
            (room_of(&event).into(), event.channel_id.to_string()),
            event.tool_call_id,
        );
        if tickets.contains_key(&key) {
            return block("A desktop request with this call ID is already waiting.");
        }
        tickets.insert(
            key,
            super::Ticket {
                scope,
                target: target.id.clone(),
                queue_key: target.driver.queue_key.clone(),
                policy: policy.clone(),
                generation,
                created: std::time::Instant::now(),
            },
        );
        selection.target = Some(target);
        crate::permissions::allow()
    }
}

async fn choose(
    input: &HumanInputHandler,
    event: &ToolCallEvent,
    targets: Vec<Target>,
) -> Result<Target, String> {
    let mut options: Vec<_> = targets
        .iter()
        .take(roomkit_tui::protocol::limits::MAX_QUESTION_OPTIONS)
        .enumerate()
        .map(|(i, t)| {
            QuestionOption::new(
                format!("{}. {}", i + 1, t.label),
                "Use for this agent in this conversation",
            )
        })
        .collect();
    let labels: Vec<_> = options.iter().map(|o| o.label.clone()).collect();
    if options.is_empty() {
        options.push(QuestionOption::new(
            "Decline",
            "Leave the desktop disconnected",
        ));
    }
    let availability = if targets.is_empty() {
        "No local Cua Driver or saved desktop was found. "
    } else {
        ""
    };
    let text = format!(
        "{availability}Choose a desktop for {} by {}. Under Other, enter a saved name or space:local:ubuntu. Manage connections in /machines.",
        event.name, event.channel_id
    );
    let item = QuestionItem::new("Desktop", text, options);
    let pending = input
        .create(
            PICK,
            serde_json::Map::from_iter([("item".into(), json!(item))]),
            CreateOptions {
                room_id: room_of(event).into(),
                channel_id: event.channel_id.to_string(),
                tool_call_id: event.tool_call_id.clone(),
                ..Default::default()
            },
        )
        .await
        .map_err(|_| "Could not open the desktop picker.")?;
    let reply = input
        .wait(
            &pending.pending_id,
            WaitOptions {
                timeout: crate::timeouts::APPROVAL,
            },
        )
        .await
        .map_err(|_| "Desktop access was declined or the picker was closed.")?;
    let value = reply.strip_prefix("Desktop: ").unwrap_or_default();
    if let Some(index) = labels.iter().position(|label| label == value) {
        return Ok(targets[index].clone());
    }
    if let Some(typed) = value.strip_prefix("in their own words: ") {
        let mut matches = targets.iter().filter(|t| t.label == typed);
        if let Some(target) = matches.next() {
            if matches.next().is_some() {
                return Err("Several machines have that name. Select one in /machines.".into());
            }
            return Ok(target.clone());
        }
        let space = typed.strip_prefix("space:").ok_or("Enter a saved machine name or space:<reference>. Configure a custom launcher in /machines.")?;
        return Target::connection(
            uuid::Uuid::new_v4().to_string(),
            &Connection::CuaSpace {
                label: space.into(),
                space: space.into(),
            },
            false,
        );
    }
    Err("Desktop access was declined. Configure another connection in /machines.".into())
}
