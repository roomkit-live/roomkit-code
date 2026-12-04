//! What the application lets each tool do, in one table: whether it runs
//! without an approval in Ask and Yolo, whether Plan permits it, and how its
//! approval card presents it. A tool missing from the table never runs.

use roomkit::ToolCallEvent;

/// One tool's treatment, before command hooks add their own decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    /// Ask and Yolo: runs without an approval, unless a hook asks for one.
    pub direct: bool,
    /// Plan: permitted, with the same approval as in Ask.
    pub plan: bool,
    /// The first line of its approval card.
    pub label: &'static str,
}

const CHANGE: &str = "Proposed workspace change · exact tool arguments";

/// Reads of the workspace, the agent's processes and archives, the outcomes the
/// engine stored, its skills, its tool catalogue and the guide, and the agent's
/// own plans, which it also writes.
const READ: Rule = Rule {
    direct: true,
    plan: true,
    label: CHANGE,
};
/// Cleanup of the agent's own processes and archives: Plan permits neither.
const CLEANUP: Rule = Rule {
    direct: true,
    plan: false,
    label: CHANGE,
};
const MUTATION: Rule = Rule {
    direct: false,
    plan: false,
    label: CHANGE,
};
const COMMAND: Rule = Rule {
    direct: false,
    plan: false,
    label: "Command · runs with your user permissions (not sandboxed)",
};
/// The engine's delegation: handing a task to another agent, following and
/// cancelling the conversation's tasks. The worker takes the conversation's
/// mode (`Policy::adopt`) and asks the person for what needs an approval, so
/// handing the task over asks none, in Plan too.
const DELEGATION: Rule = Rule {
    direct: true,
    plan: true,
    label: CHANGE,
};
/// Every MCP tool, whatever its name says: servers are configured outside
/// the application and their effects are unknown.
const MCP: Rule = Rule {
    direct: false,
    plan: false,
    label: "MCP server tool · may access external resources or modify data; exact arguments",
};

/// Every tool an agent can select, MCP tools and patch previews aside (see
/// `rule_for`).
const RULES: &[(&str, Rule)] = &[
    // Asking the person changes nothing: it needs no approval, in Plan too.
    (crate::names::ASK_USER, READ),
    ("activate_skill", READ),
    ("read_skill_reference", READ),
    ("find_tools", READ),
    ("list_tools", READ),
    (crate::names::LIST_EXECUTORS, READ),
    ("list", READ),
    ("glob", READ),
    ("grep", READ),
    ("read", READ),
    ("diff", READ),
    ("code_outline", READ),
    ("process_status", READ),
    ("process_read", READ),
    ("output_read", READ),
    // The engine's own, which every agent declares to page an outcome the
    // engine stored in its place (roomkit-rs RMK-1228).
    ("read_stored_result", READ),
    ("plan_create", READ),
    ("plan_read", READ),
    ("plan_list", READ),
    ("plan_update", READ),
    ("plan_delete", READ),
    ("docs_list", READ),
    ("docs_search", READ),
    ("docs_read", READ),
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
    ("process_stop", CLEANUP),
    ("output_forget", CLEANUP),
    // Runs as a read while it only previews; see `rule_for`.
    ("patch", MUTATION),
    ("memory", MUTATION),
    ("write", MUTATION),
    ("edit", MUTATION),
    ("shell", COMMAND),
    (crate::names::CARGO_TEST, COMMAND),
    ("process_start", COMMAND),
    (
        "process_write",
        Rule {
            direct: false,
            plan: false,
            label: "Process input · may trigger further actions in the running command",
        },
    ),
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
    (
        crate::names::COMPUTER_LIST_WINDOWS,
        Rule {
            direct: false,
            plan: true,
            label: "Desktop observation · shares visible window titles and applications with the model",
        },
    ),
    (
        crate::names::COMPUTER_INSPECT_WINDOW,
        Rule {
            direct: false,
            plan: true,
            label: "Window inspection · shares accessible text and any requested screenshot with the model",
        },
    ),
    // Network reads keep Ask's approval, even in Plan.
    (
        "web_fetch",
        Rule {
            direct: false,
            plan: true,
            label: "Web request · retrieves this public URL",
        },
    ),
    (
        "web_search",
        Rule {
            direct: false,
            plan: true,
            label: "Web search · sends this query to Exa's anonymous service",
        },
    ),
];

/// The rules as the system prompt states them, for the tools `has` names:
/// the lists come from the table, so the prompt follows it, and name no tool
/// the agent lacks; the clauses on patch previews and MCP tools state
/// `rule_for`.
pub(crate) fn summary(has: impl Fn(&str) -> bool) -> String {
    let names = |keep: fn(&Rule) -> bool| {
        let names: Vec<&str> = RULES
            .iter()
            .filter(|(name, rule)| keep(rule) && has(name))
            .map(|(name, _)| *name)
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
    if name.starts_with("mcp__") {
        return Some(MCP);
    }
    RULES
        .iter()
        .find(|(listed, _)| *listed == name)
        .map(|(_, rule)| *rule)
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
        for name in crate::profiles::model::TOOLS.iter().chain(&others) {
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
    fn a_patch_runs_directly_only_as_a_preview() {
        for preview in [json!({}), json!({"dry_run": true})] {
            assert_eq!(rule_for("patch", &arguments(preview)), Some(READ));
        }
        let applied = rule_for("patch", &arguments(json!({"dry_run": false}))).unwrap();
        assert!(!applied.direct && !applied.plan);
    }

    #[test]
    fn plan_permits_reads_and_web_requests_but_no_effect() {
        let plan: Vec<&str> = RULES
            .iter()
            .filter(|(_, rule)| rule.plan)
            .map(|(name, _)| *name)
            .collect();
        for effect in ["write", "edit", "shell", "process_start", "process_write"] {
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
