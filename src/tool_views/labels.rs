//! The activity line of a call that carries no intention: the call in a few
//! words, read from its arguments. The calls whose arguments say nothing of
//! their purpose ask the model for an intention instead
//! ([`crate::agent::asks_intent`]).

use roomkit_tui::protocol::ToolCall;
use serde_json::Value;
use std::borrow::Cow;

/// Make controls visible even on frontends which strip them.
pub(super) fn literal(value: &str) -> Cow<'_, str> {
    let escape = |c: char| c.is_control() || crate::sessions::names::reorders(c);
    if !value.chars().any(escape) {
        return Cow::Borrowed(value);
    }
    let mut shown = String::new();
    for c in value.chars() {
        if escape(c) {
            shown.extend(c.escape_debug());
        } else {
            shown.push(c);
        }
    }
    Cow::Owned(shown)
}

pub(super) fn test_command(call: &ToolCall) -> Option<String> {
    let program = call.arguments.get("program")?.as_str()?;
    let args = call.arguments.get("args").and_then(Value::as_array);
    let words =
        std::iter::once(program).chain(args.into_iter().flatten().filter_map(Value::as_str));
    Some(
        words
            .map(|word| {
                if !word.is_empty()
                    && word
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"./_+=:@%-".contains(&c))
                {
                    word.to_owned()
                } else {
                    format!("{word:?}")
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// `call` in a few words; `None` leaves the activity line to the tool's name.
pub(super) fn activity(call: &ToolCall) -> Option<String> {
    let text = |name: &str| {
        call.arguments
            .get(name)
            .and_then(Value::as_str)
            .map(literal)
    };
    let on = |verb: &str, name: &str| text(name).map(|value| format!("{verb} {value}"));
    match call.name.as_str() {
        crate::names::RUN_TESTS => test_command(call).map(|cmd| format!("Run tests with {cmd}")),
        "read" => on("Read", "path"),
        "code_outline" => on("Outline", "path"),
        "list" => Some(format!("List {}", text("path").as_deref().unwrap_or("."))),
        "glob" => on("Find", "pattern"),
        "grep" => on("Search for", "pattern"),
        "write" => on("Write", "path"),
        "edit" => on("Edit", "path"),
        "move" | "copy" => {
            let verb = if call.name == "move" { "Move" } else { "Copy" };
            Some(format!(
                "{verb} {} → {}",
                text("source")?,
                text("destination")?
            ))
        }
        "make_directory" => on("Create directory", "path"),
        "trash" => on("Move to trash", "path"),
        "diff" => Some(format!(
            "Compare {} and {}",
            text("old_path")?,
            text("new_path")?
        )),
        "patch" => {
            let changes = call.arguments.get("changes")?.as_array()?.len();
            let plural = if changes == 1 { "" } else { "s" };
            let mode = if call.arguments["dry_run"].as_bool().unwrap_or(true) {
                "Preview patch to"
            } else {
                "Patch"
            };
            Some(format!("{mode} {changes} file{plural}"))
        }
        crate::names::COMPUTER_ACT => on("Operate window", "window_id"),
        crate::names::COMPUTER_LIST_WINDOWS => Some("List desktop windows".to_owned()),
        crate::names::COMPUTER_INSPECT_WINDOW => on("Inspect window", "window_id"),
        "web_fetch" => on("Fetch", "url"),
        "web_search" => on("Search the web for", "query"),
        "process_status" if call.arguments["wait_for_exit"] == true => {
            Some(text("process_id").map_or_else(
                || "Wait for a process to finish".to_owned(),
                |id| format!("Wait for process {id}"),
            ))
        }
        "process_status" => Some(text("process_id").map_or_else(
            || "List processes".to_owned(),
            |id| format!("Check process {id}"),
        )),
        "process_read" => on("Read process", "process_id"),
        "process_write" => on("Write to process", "process_id"),
        "process_stop" => on("Stop process", "process_id"),
        "output_read" => on("Read output", "archive_id"),
        "output_forget" => on("Forget output", "archive_id"),
        "plan_create" => on("Create plan", "title"),
        "plan_read" => on("Read plan", "plan_id"),
        "plan_list" => Some("List plans".to_owned()),
        "plan_update" => on("Update plan", "plan_id"),
        "plan_delete" => on("Delete plan", "plan_id"),
        "docs_list" => Some("List the guide".to_owned()),
        "docs_search" => on("Search the guide for", "query"),
        "docs_read" => on("Read the guide's", "document_id"),
        "activate_skill" => on("Load skill", "name"),
        "read_skill_reference" => on("Read skill reference", "filename"),
        _ => None,
    }
}

/// `call` on a line of plain text: the command itself for a call that runs
/// one, which the activity line leaves to the model's intention; otherwise the
/// activity line's words, down to the tool's name.
pub(crate) fn plain_label(call: &ToolCall) -> String {
    let command = call.arguments.get("command").and_then(Value::as_str);
    match (call.name.as_str(), command) {
        ("shell", Some(command)) => format!("Run {}", literal(command)),
        ("process_start", Some(command)) => format!("Start {}", literal(command)),
        _ => activity(call)
            .or_else(|| {
                call.intent
                    .as_deref()
                    .filter(|intent| !intent.trim().is_empty())
                    .map(|intent| format!("{} · {}", literal(&call.name), literal(intent)))
            })
            .unwrap_or_else(|| literal(&call.name).into_owned()),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use roomkit_tui::protocol::{ToolCall, ToolState};
    use serde_json::{Value, json};

    use super::{activity, plain_label};

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall::new("c1", name, arguments, ToolState::Running)
    }

    #[test]
    fn a_call_reads_from_its_arguments() {
        for (name, arguments, label) in [
            ("read", json!({"path": "src/main.rs"}), "Read src/main.rs"),
            ("list", json!({}), "List ."),
            ("grep", json!({"pattern": "todo"}), "Search for todo"),
            (
                "diff",
                json!({"old_path": "a", "new_path": "b"}),
                "Compare a and b",
            ),
            (
                "patch",
                json!({"changes": [1, 2]}),
                "Preview patch to 2 files",
            ),
            (
                "patch",
                json!({"changes": [1], "dry_run": false}),
                "Patch 1 file",
            ),
            (
                "read",
                json!({"path": "left\u{202e}right\n"}),
                r"Read left\u{202e}right\n",
            ),
            ("process_status", json!({}), "List processes"),
            (
                "process_status",
                json!({"wait_for_exit":true}),
                "Wait for a process to finish",
            ),
            (
                "process_status",
                json!({"process_id":"p1","wait_for_exit":true}),
                "Wait for process p1",
            ),
            (
                "process_status",
                json!({"process_id": "p1"}),
                "Check process p1",
            ),
            ("plan_list", json!({}), "List plans"),
        ] {
            assert_eq!(activity(&call(name, arguments)).unwrap(), label);
        }
    }

    #[test]
    fn plain_text_names_the_command_a_call_runs() {
        for (name, arguments, label) in [
            ("shell", json!({"command": "cargo test"}), "Run cargo test"),
            (
                "shell",
                json!({"command": "echo a\n\u{061c}b"}),
                r"Run echo a\n\u{61c}b",
            ),
            (
                "process_start",
                json!({"command": "make serve"}),
                "Start make serve",
            ),
            ("read", json!({"path": "src/main.rs"}), "Read src/main.rs"),
        ] {
            let said = call(name, arguments).with_intent("What the model says");
            assert_eq!(plain_label(&said), label);
        }
    }

    #[test]
    fn plain_text_falls_back_on_the_intention_then_the_name() {
        let intended = call("mcp__s__t", json!({})).with_intent("Open the ticket");
        assert_eq!(plain_label(&intended), "mcp__s__t · Open the ticket");
        assert_eq!(plain_label(&call("mcp__s__t", json!({}))), "mcp__s__t");
    }

    #[test]
    fn a_tool_or_an_argument_it_does_not_know_leaves_the_name() {
        assert_eq!(activity(&call("read", json!({}))), None);
        assert_eq!(activity(&call("shell", json!({"command": "ls"}))), None);
        assert_eq!(activity(&call("mcp__s__t", json!({}))), None);
    }
}
