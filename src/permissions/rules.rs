//! Approval rules for profile tools, engine tools and argument-specific requests.

use roomkit::ToolCallEvent;

use crate::tool_catalog::{READ, Rule, profile_rules};

/// The engine's delegation: handing a task to another agent, following and
/// cancelling the conversation's tasks. The worker takes the conversation's
/// mode (`Policy::adopt`) and asks the person for what needs an approval, so
/// handing the task over asks none, in Plan too.
const DELEGATION: Rule = READ;
/// Every MCP tool, whatever its name says: servers are configured outside
/// the application and their effects are unknown.
const MCP: Rule = Rule {
    direct: false,
    plan: false,
    label: "MCP server tool · may access external resources or modify data; exact arguments",
};

/// Tools supplied by the engine or the application outside the profile editor.
const RUNTIME_RULES: &[(&str, Rule)] = &[
    // Asking the person changes nothing: it needs no approval, in Plan too.
    (crate::names::ASK_USER, READ),
    ("activate_skill", READ),
    ("read_skill_reference", READ),
    ("find_tools", READ),
    ("list_tools", READ),
    (crate::names::LIST_EXECUTORS, READ),
    // The engine's own, which every agent declares to page an outcome the
    // engine stored in its place (roomkit-rs RMK-1228).
    ("read_stored_result", READ),
    (crate::names::ASK_PEER, DELEGATION),
    (crate::names::ANSWER_PEER, DELEGATION),
    (
        crate::names::SEND_MESSAGE,
        Rule {
            direct: false,
            plan: true,
            label: "Session message · sends this text to another session",
        },
    ),
    (crate::names::LIST_SESSIONS, READ),
    ("delegate_task", DELEGATION),
    ("task_status", DELEGATION),
    ("cancel_task", DELEGATION),
    (
        "plan_mode_enter",
        Rule {
            direct: false,
            plan: false,
            label: "Mode change · this conversation moves to Plan: no project changes or commands until you approve a plan",
        },
    ),
    // Its card shows the stored plan (`modes::approve_exit`).
    (
        "plan_mode_exit",
        Rule {
            direct: false,
            plan: true,
            label: "Plan approval",
        },
    ),
];

fn rules() -> impl Iterator<Item = (&'static str, Rule)> {
    profile_rules().chain(RUNTIME_RULES.iter().copied())
}

/// The native tools that may need the user's approval under Ask.
pub(crate) fn reviewed_tools() -> impl Iterator<Item = &'static str> {
    rules().filter_map(|(name, rule)| (!rule.direct).then_some(name))
}

/// The rules as the system prompt states them, for the tools `has` names:
/// the lists come from the table, so the prompt follows it, and name no tool
/// the agent lacks; the clauses on patch previews and MCP tools state
/// `rule_for`.
pub(crate) fn summary(has: impl Fn(&str) -> bool) -> String {
    let names = |keep: fn(&Rule) -> bool| {
        let names: Vec<&str> = rules()
            .filter(|(name, rule)| keep(rule) && has(name))
            .map(|(name, _)| name)
            .collect();
        match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            Some(_) => names.join(""),
            None => "none".into(),
        }
    };
    let memory = if has("memory") {
        " Project memory lookups run directly, including in Plan. Saving or forgetting a note requires Ask approval and is blocked in Plan."
    } else {
        ""
    };
    let messages = if has(crate::names::SEND_MESSAGE) {
        " Messages to this conversation's child rooms or task:<id> run directly."
    } else {
        ""
    };
    format!(
        "In Ask mode these tools run without approval: {}, as does patch while it only previews. Every other tool, MCP tools included, asks for approval before it runs. In Yolo mode selected tools run without prompts. Plan permits only these tools without approval: {}, plus patch while it only previews; it also permits {}, with approval. A command hook may still refuse a call or require its approval.{memory}{messages}",
        names(|rule| rule.direct),
        names(|rule| rule.direct && rule.plan),
        names(|rule| !rule.direct && rule.plan),
    )
}

/// The rule for this call, or none: such a tool is blocked.
pub(crate) fn rule(event: &ToolCallEvent) -> Option<Rule> {
    if event.name == crate::names::SEND_MESSAGE
        && let (Some(room), Some(to)) = (
            &event.room_id,
            event.arguments.get("to").and_then(|v| v.as_str()),
        )
        && crate::messages::is_child_address(room.as_str(), to)
    {
        return Some(DELEGATION);
    }
    rule_for(event.name.as_str(), &event.arguments)
}

fn rule_for(name: &str, arguments: &serde_json::Map<String, serde_json::Value>) -> Option<Rule> {
    if name.starts_with("mcp__") {
        return Some(MCP);
    }
    let (_, base) = rules().find(|(listed, _)| *listed == name)?;
    // Only this address form is guaranteed to resolve exclusively within the
    // caller's own delegated tasks. Bare addresses can fall back to a peer.
    if name == crate::names::SEND_MESSAGE
        && arguments
            .get("to")
            .and_then(|v| v.as_str())
            .is_some_and(|to| to.starts_with("task:"))
    {
        return Some(DELEGATION);
    }
    // The tool's schema defines an omitted dry_run as true.
    if name == "patch" && arguments.get("dry_run").is_none_or(|value| value == true) {
        return Some(READ);
    }
    if name == "memory"
        && matches!(
            arguments.get("action").and_then(|v| v.as_str()),
            Some("search" | "read" | "history")
        )
    {
        return Some(READ);
    }
    Some(base)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "A missing rule fails the test")]
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn the_summary_names_only_the_tools_an_agent_has() {
        let summary = summary(|name| name == "read" || name == "shell");
        assert!(
            summary.contains("without approval: read, as does patch"),
            "{summary}"
        );
        assert!(!summary.contains("plan_create"), "{summary}");
        assert!(!summary.contains("shell"), "{summary}");
        let none = summary_of_nothing();
        assert!(none.contains("without approval: none,"), "{none}");
    }

    fn summary_of_nothing() -> String {
        summary(|_| false)
    }

    fn arguments(value: serde_json::Value) -> Map<String, serde_json::Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn every_tool_an_agent_can_select_has_a_rule() {
        let others = [
            "activate_skill",
            "read_skill_reference",
            "find_tools",
            "list_tools",
            "read_stored_result",
            "plan_mode_enter",
            "plan_mode_exit",
        ];
        let mut ids = std::collections::BTreeSet::new();
        for (id, _) in rules() {
            assert!(ids.insert(id), "duplicate tool rule for {id}");
        }
        for name in crate::tool_catalog::agent_profile_tools()
            .map(|(_, id, _)| id)
            .chain(others)
        {
            assert!(rule_for(name, &Map::new()).is_some(), "{name} has no rule");
        }
    }

    #[test]
    fn unknown_tools_have_no_rule_and_mcp_tools_always_ask() {
        assert_eq!(rule_for("rm_rf", &Map::new()), None);
        let mcp = rule_for("mcp__files__read", &Map::new()).unwrap();
        assert!(!mcp.direct && !mcp.plan);
    }

    #[test]
    fn group_messages_and_replies_require_approval_in_ask_and_plan() {
        for address in [
            json!({"to":"peer:review"}),
            json!({"to":"review"}),
            json!({"reply_to":"session-msg-1"}),
        ] {
            let rule = rule_for(crate::names::SEND_MESSAGE, &arguments(address)).unwrap();
            assert!(!rule.direct && rule.plan);
        }
        assert_eq!(
            rule_for(
                crate::names::SEND_MESSAGE,
                &arguments(json!({"to":"task:review"}))
            ),
            Some(DELEGATION)
        );
    }

    #[test]
    fn file_management_requires_selection_and_approval_and_is_blocked_in_plan() {
        for name in ["move", "copy", "make_directory", "trash"] {
            assert!(!crate::tool_catalog::DEFAULT_TOOL_IDS.contains(&name));
            let rule = rule_for(name, &Map::new()).unwrap();
            assert!(!rule.direct && !rule.plan);
        }
    }

    #[test]
    fn a_patch_runs_directly_only_as_a_preview() {
        for preview in [json!({}), json!({"dry_run": true})] {
            assert_eq!(rule_for("patch", &arguments(preview)), Some(READ));
        }
        let applied = rule_for("patch", &arguments(json!({"dry_run": false}))).unwrap();
        assert!(!applied.direct && !applied.plan);
    }

    #[test]
    fn plan_permits_reads_and_web_requests_but_no_effect() {
        let plan: Vec<&str> = rules()
            .filter(|(_, rule)| rule.plan)
            .map(|(name, _)| name)
            .collect();
        for effect in [
            "write",
            "edit",
            crate::names::RUN_TESTS,
            "shell",
            "process_start",
            "process_write",
        ] {
            assert!(!plan.contains(&effect), "{effect}");
        }
        for cleanup in ["process_stop", "output_forget"] {
            let rule = rule_for(cleanup, &Map::new()).unwrap();
            assert!(rule.direct && !rule.plan, "{cleanup}");
        }
        for name in [
            "web_fetch",
            "web_search",
            crate::names::COMPUTER_LIST_WINDOWS,
            crate::names::COMPUTER_INSPECT_WINDOW,
        ] {
            let rule = rule_for(name, &Map::new()).unwrap();
            assert!(!rule.direct && rule.plan, "{name}");
        }
    }
}
