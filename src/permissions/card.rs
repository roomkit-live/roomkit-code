//! The approval card for one tool call: its exact arguments, a command shown
//! as the shell would run it, and a one-line summary for the queue.

use roomkit::ToolCallEvent;
use roomkit_tui_engine::PermissionRequest;

/// Larger cards are refused rather than cut: the user approves exactly what
/// runs.
const MAX_DETAIL: usize = 65_536;

type Arguments = serde_json::Map<String, serde_json::Value>;

/// The request for approving `event`, headed by its rule's `label` and by a
/// hook's reason for asking; the reason for refusing the call when it cannot
/// be shown in full.
pub(super) fn request(
    event: &ToolCallEvent,
    label: &str,
    review: Option<String>,
) -> Result<PermissionRequest, &'static str> {
    let (name, arguments) = (event.name.as_str(), &event.arguments);
    let detail = detail(name, arguments, label, review)?;
    Ok(
        PermissionRequest::new(format!("Allow {name}?"), detail, crate::timeouts::APPROVAL)
            .with_summary(summary(name, arguments)),
    )
}

/// The card's body: the hook's reason, the label and the exact arguments.
fn detail(
    name: &str,
    arguments: &Arguments,
    label: &str,
    review: Option<String>,
) -> Result<String, &'static str> {
    let Ok(pretty) = serde_json::to_string_pretty(arguments) else {
        return Err("Could not present the action for approval.");
    };
    let detail = command(name, arguments, label).unwrap_or_else(|| format!("{label}:\n{pretty}"));
    let detail = if let Some(reason) = review {
        format!("{}{detail}", hook_header(&reason))
    } else {
        detail
    };
    let detail = visible(&detail);
    if detail.len() > MAX_DETAIL {
        return Err("The action is too large to review; split it into smaller calls.");
    }
    Ok(detail)
}

pub(super) fn hook_header(reason: &str) -> String {
    format!("Hook requires review: {}\n\n", visible(reason))
}

/// Quote file contents and reserve the complete approval including the call ID.
/// If the proposal fills the card, only the comparison may be shortened.
pub(super) fn show_diff(detail: &mut String, diff: &str, header: Option<&str>) {
    const TITLE: &str = "Local file preview\n";
    const END: &str = "\n\n";
    const CUT: &str = "\n[Preview truncated]";
    let space = MAX_DETAIL.saturating_sub(detail.len() + TITLE.len() + END.len());
    if space <= CUT.len() {
        return;
    }
    let mut text = visible(diff)
        .lines()
        .map(|line| format!("│ {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    if text.len() > space {
        text.truncate(text.floor_char_boundary(space - CUT.len()));
        text.push_str(CUT);
    }
    let start = header
        .filter(|prefix| detail.starts_with(prefix))
        .map_or(0, str::len);
    detail.insert_str(start, &format!("{TITLE}{text}{END}"));
}

/// serde_json already quotes C0 controls inside strings. Escape characters
/// the frontend would otherwise discard or reorder, retaining valid JSON.
fn visible(text: &str) -> String {
    use std::fmt::Write;
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if (c.is_control() && c != '\n') || crate::sessions::names::reorders(c) {
            let _ = write!(shown, "\\u{:04x}", c as u32);
        } else {
            shown.push(c);
        }
    }
    shown
}

/// A command as the shell runs it, its other parameters below; control
/// characters other than newlines are shown escaped.
fn command(name: &str, arguments: &Arguments, label: &str) -> Option<String> {
    if !matches!(name, "shell" | "process_start") {
        return None;
    }
    let mut parameters = arguments.clone();
    let command = parameters.remove("command")?.as_str()?.to_owned();
    let command = if command
        .chars()
        .any(|c| (c.is_control() && c != '\n') || crate::sessions::names::reorders(c))
    {
        serde_json::to_string(&command).unwrap_or_default()
    } else {
        command
    };
    Some(format!(
        "{label}\n\n$ {command}\n\nOther parameters:\n{}",
        serde_json::to_string_pretty(&parameters).unwrap_or_default()
    ))
}

/// The tool and the start of its main target, on one line.
fn summary(name: &str, arguments: &Arguments) -> String {
    let transfer = matches!(name, "move" | "copy")
        .then(|| {
            Some(format!(
                "{} → {}",
                arguments.get("source")?.as_str()?,
                arguments.get("destination")?.as_str()?
            ))
        })
        .flatten();
    let target = transfer.as_deref().or_else(|| {
        ["command", "program", "path", "url", "query", "process_id"]
            .iter()
            .find_map(|key| arguments.get(*key).and_then(serde_json::Value::as_str))
    });
    let Some(target) = target else {
        return name.into();
    };
    let compact = target.split_whitespace().collect::<Vec<_>>().join(" ");
    let preview: String = compact.chars().take(96).collect();
    let ellipsis = if preview.len() < compact.len() {
        "…"
    } else {
        ""
    };
    visible(&format!("{name} · {preview}{ellipsis}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "A refused card fails the test")]
    use super::*;
    use serde_json::json;

    fn arguments(value: serde_json::Value) -> Arguments {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn a_command_is_shown_as_the_shell_runs_it_with_controls_escaped() {
        let plain = arguments(json!({"command": "cargo test\n", "timeout_ms": 1000}));
        let shown = detail("shell", &plain, "Command", None).unwrap();
        assert!(shown.starts_with("Command\n\n$ cargo test\n"), "{shown}");
        assert!(shown.contains("Other parameters:") && shown.contains("timeout_ms"));
        let hidden = arguments(json!({"command": "echo hi\u{1b}[2J"}));
        let shown = detail("process_start", &hidden, "Command", None).unwrap();
        assert!(shown.contains(r#"$ "echo hi\u001b[2J""#), "{shown}");
        // Another tool shows its exact arguments under its label.
        let write = arguments(json!({"path": "a.rs"}));
        let shown = detail("write", &write, "Change", None).unwrap();
        assert!(shown.starts_with("Change:\n{"), "{shown}");
    }

    #[test]
    fn message_approval_shows_formatting_controls_in_its_arguments() {
        let args = arguments(json!({"to":"peer:review", "text":"one\u{202e}two\u{85}three"}));
        let body = detail("send_message", &args, "Session message", None).unwrap();
        assert!(body.contains(r"one\u202etwo\u0085three"));
    }

    #[test]
    fn a_hooks_reason_heads_the_card() {
        let shown = detail("read", &Arguments::new(), "Change", Some("audit".into())).unwrap();
        assert!(shown.starts_with("Hook requires review: audit\n\nChange:"));
    }

    #[test]
    fn preview_preserves_the_hook_arguments_and_call_id_within_the_card_limit() {
        let header = hook_header("check\n\nthis");
        let suffix = "Change:\n{}\nTool call ID: \"x\"";
        let mut card = format!("{header}{suffix}");
        let diff = format!("+\u{1b}\u{202e}\n{}", "é".repeat(MAX_DETAIL));
        show_diff(&mut card, &diff, Some(&header));
        assert!(card.len() <= MAX_DETAIL);
        assert!(card.starts_with(&header) && card.ends_with(suffix));
        assert!(card.contains(r"│ +\u001b\u202e") && card.contains("[Preview truncated]"));
    }

    #[test]
    fn a_card_too_large_to_show_in_full_is_refused() {
        let large = arguments(json!({"path": "a.rs", "content": "x".repeat(MAX_DETAIL)}));
        assert!(detail("write", &large, "Change", None).is_err());
    }

    #[test]
    fn the_summary_names_the_tool_and_the_start_of_its_target() {
        assert_eq!(summary("diff", &Arguments::new()), "diff");
        let transfer = arguments(json!({"source":"src/old.rs","destination":"src/new.rs"}));
        assert_eq!(summary("move", &transfer), "move · src/old.rs → src/new.rs");
        let spaced = arguments(json!({"command": "cargo   test\n  --all"}));
        assert_eq!(summary("shell", &spaced), "shell · cargo test --all");
        let long = arguments(json!({"query": "q".repeat(97)}));
        assert_eq!(
            summary("web_search", &long),
            format!("web_search · {}…", "q".repeat(96))
        );
        let exact = arguments(json!({"query": "q".repeat(96)}));
        assert_eq!(
            summary("web_search", &exact),
            format!("web_search · {}", "q".repeat(96))
        );
    }
}
