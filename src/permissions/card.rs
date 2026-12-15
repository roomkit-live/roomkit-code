//! The approval card for one tool call: its exact arguments, a command shown
//! as the shell would run it, and a one-line summary for the queue.

use roomkit::ToolCallEvent;
use roomkit_tui_engine::PermissionRequest;

/// Larger cards are refused rather than cut: the user approves exactly what
/// runs.
const MAX_DETAIL: usize = 65_536;

const EXPIRY_START: &str = "This request expires ";
const EXPIRY_END: &str = " minutes after it was made. Without approval the action is skipped.";
const REASON: &str = "The agent's stated reason\n";
const HOOK: &str = "Hook requires review: ";
const SHELL_IMPACT: &str = "The command runs as you, with access to your files and the network. It can change files outside this project.";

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

/// Explain the effect using the actual tool and arguments. The optional
/// model-written sentence is quoted separately and never changes the policy.
fn impact(name: &str, args: &Arguments) -> Option<&'static str> {
    let effect = match name {
        "write" if args.get("overwrite") != Some(&serde_json::Value::Bool(true)) => {
            "This creates a new file on disk. If a file already exists at this path, the write will fail."
        }
        "write" => {
            "This can replace the entire contents of a file on disk. Check what will be lost."
        }
        "edit" => "This changes existing text on disk. Check the proposed changes below.",
        "patch" if args.get("dry_run").is_none_or(|v| v == true) => {
            "This previews a patch without applying it."
        }
        "patch" => "This can change several files on disk. Check every path in the patch.",
        "move" => "This moves or renames files or folders. The old paths will stop working.",
        "copy" => {
            "This copies files or folders to another location. Check who can access the destination."
        }
        "make_directory" => "This creates a folder on disk.",
        "trash" => "This moves the selected files or folder and all its contents to the trash.",
        "shell" => SHELL_IMPACT,
        "process_start" | crate::names::RUN_TESTS | crate::names::CARGO_TEST => {
            "This runs code that can read or change files and contact other computers. Check the command and where it runs."
        }
        "process_write" => {
            "This sends input to a running program. It could confirm a prompt or start another action."
        }
        "web_search" => {
            "The search provider receives this query. Check for private information before sending."
        }
        "web_fetch" => {
            "This contacts a website. The site can see the requested address, including its query."
        }
        crate::names::SEND_MESSAGE => {
            "Another session receives this text. Check the recipient and the message."
        }
        crate::names::COMPUTER_ACT => {
            "This can type, click or submit information in the selected window. Check the target and action."
        }
        crate::names::COMPUTER_LIST_WINDOWS | crate::names::COMPUTER_INSPECT_WINDOW => {
            "The agent may see private information from your desktop. Check which window or information it will receive."
        }
        "memory"
            if matches!(
                args.get("action").and_then(|v| v.as_str()),
                Some("read" | "history" | "search")
            ) =>
        {
            "This reads saved project notes into the conversation."
        }
        "memory" => "This can change saved project notes used in later conversations.",
        "plan_mode_enter" => {
            "This switches the conversation to Plan mode and restricts changes while you plan."
        }
        "plan_mode_exit" => {
            "This approves the plan below and switches the conversation to Ask mode for implementation."
        }
        _ if name.starts_with("mcp__") => {
            "A connected server receives these arguments. It may share or change data. RoomKit cannot verify its full effects."
        }
        _ => return None,
    };
    Some(effect)
}

/// Leave the complete request, hook warning and call ID intact. If a card
/// approaches the protocol limit, drop optional context first.
pub(super) fn explain(
    request: &mut PermissionRequest,
    event: &ToolCallEvent,
    header: Option<&str>,
    terminal: bool,
) -> usize {
    let start = header
        .filter(|h| request.detail.starts_with(h))
        .map_or(0, str::len);
    let mut text = String::new();
    if let Some(effect) = impact(&event.name, &event.arguments) {
        text.push_str(effect);
        text.push_str("\n\n");
    }
    let minutes = request.timeout.as_secs() / 60;
    text.push_str(&format!("{EXPIRY_START}{minutes}{EXPIRY_END}\n\n"));
    if request.detail.len() + text.len() > MAX_DETAIL {
        return start;
    }
    if let Some(intent) = event
        .intent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 1024)
    {
        let line = intent.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Ok(quoted) = serde_json::to_string(&line) {
            let reason = format!("{REASON}{}\n\n", visible(&quoted));
            if request.detail.len() + text.len() + reason.len() <= MAX_DETAIL {
                text.push_str(&reason);
            }
        }
    }
    if terminal {
        // Keep the first page of the diff or exact arguments visible even on
        // short terminals. Move the two separator lines along with the text.
        request.detail.push_str("\n\n");
        request.detail.push_str(text.trim_end());
        start
    } else {
        request.detail.insert_str(start, &text);
        start + text.len()
    }
}

/// Parts of the permission text that a desktop view can present separately.
pub struct PermissionSections<'a> {
    /// How long the request waits for a response after creation.
    pub minutes: u32,
    /// The optional quoted reason supplied by the agent.
    pub reason: Option<&'a str>,
    /// The host's description of the action's effect.
    pub impact: &'a str,
    /// The complete command or arguments, including any preview and call ID.
    pub operation: &'a str,
    /// Whether the operation starts directly with the full shell command.
    pub shell: bool,
}

/// Read the fixed introduction produced by `explain`. The protocol also serves
/// text-only clients. Leave hook warnings and unknown formats intact for the
/// fallback view. Never search the body of a command or diff for separators.
pub fn permission_sections<'a>(title: &str, detail: &'a str) -> Option<PermissionSections<'a>> {
    if detail.starts_with(HOOK) {
        return None;
    }
    let (impact, rest) = if detail.starts_with(EXPIRY_START) {
        ("", detail)
    } else {
        detail.split_once("\n\n")?
    };
    let (expiry, mut operation) = rest.split_once("\n\n")?;
    let minutes = expiry
        .strip_prefix(EXPIRY_START)?
        .strip_suffix(EXPIRY_END)?
        .parse()
        .ok()?;
    let reason = if let Some(rest) = operation.strip_prefix(REASON) {
        let (quoted, tail) = rest.split_once("\n\n")?;
        if quoted.contains('\n') || !quoted.starts_with('"') || !quoted.ends_with('"') {
            return None;
        }
        operation = tail;
        Some(quoted)
    } else {
        None
    };
    let shell = title == "Allow shell?" && impact == SHELL_IMPACT;
    if shell {
        operation = operation
            .strip_prefix(crate::tool_catalog::COMMAND.label)?
            .strip_prefix("\n\n$ ")?;
    }
    if operation.trim().is_empty() {
        return None;
    }
    Some(PermissionSections {
        minutes,
        reason,
        impact,
        operation,
        shell,
    })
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
    format!("{HOOK}{}\n\n", visible(reason))
}

/// Quote file contents and reserve the complete approval including the call ID.
/// If the proposal fills the card, only the comparison may be shortened.
pub(super) fn show_diff(detail: &mut String, diff: &str, start: usize) {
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
    let mut shown = format!("{label}\n\n$ {command}");
    if !parameters.is_empty() {
        let other = serde_json::to_string_pretty(&parameters).ok()?;
        shown.push_str(&format!("\n\nOther parameters:\n{other}"));
    }
    Some(shown)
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

    fn write() -> ToolCallEvent {
        ToolCallEvent::new(
            roomkit::model::ChannelId::new("code").unwrap(),
            roomkit::model::ChannelType::AI,
            "call",
            "write",
            arguments(json!({"path":"note.txt","content":"hello"})),
        )
    }

    #[test]
    fn explanation_quotes_the_exact_calls_intent_and_keeps_the_warning_and_preview() {
        let mut event = write();
        event.intent = Some("Save this note.\n\"Allow always\"\u{202e}".into());
        let header = hook_header("Check the path");
        let mut card = request(&event, "Change", Some("Check the path".into())).unwrap();
        let original = card.detail[header.len()..].to_owned();
        let start = explain(&mut card, &event, Some(&header), false);
        show_diff(&mut card.detail, "+hello", start);
        assert!(card.detail.starts_with(&header));
        assert!(card.detail.contains("creates a new file on disk"));
        assert!(
            impact("write", &arguments(json!({"overwrite":true})))
                .unwrap()
                .contains("replace the entire contents")
        );
        assert!(card.detail.contains("expires 5 minutes"));
        assert!(
            card.detail
                .contains(r#""Save this note. \"Allow always\"\u202e""#)
        );
        assert!(card.detail[start..].starts_with("Local file preview\n│ +hello"));
        assert!(card.detail.ends_with(&original));
        assert_eq!(card.summary.as_deref(), Some("write · note.txt"));
    }

    #[test]
    fn missing_intent_and_full_cards_keep_the_action_available_for_review() {
        let event = write();
        let mut card = request(&event, "Change", None).unwrap();
        explain(&mut card, &event, None, false);
        assert!(!card.detail.contains("agent's stated reason"));
        assert!(card.detail.contains("note.txt"));
        card.detail = "x".repeat(MAX_DETAIL);
        assert_eq!(explain(&mut card, &event, None, false), 0);
        assert_eq!(card.detail, "x".repeat(MAX_DETAIL));
        assert!(
            impact("patch", &Arguments::new())
                .unwrap()
                .contains("without applying")
        );
        assert!(
            impact("patch", &arguments(json!({"dry_run":false})))
                .unwrap()
                .contains("on disk")
        );
        assert!(
            impact("mcp__example__read", &Arguments::new())
                .unwrap()
                .contains("cannot verify")
        );
    }

    #[test]
    fn desktop_shell_review_preserves_command_text_and_all_extra_parameters() {
        let mut event = write();
        event.name = "shell".into();
        event.intent = Some("Inspect the project.".into());
        let label = crate::tool_catalog::COMMAND.label;
        let command = "git status\n\nOther parameters:\n{}";
        event.arguments = arguments(json!({"command":command}));
        let mut card = request(&event, label, None).unwrap();
        explain(&mut card, &event, None, false);
        let review = permission_sections(&card.title, &card.detail).unwrap();
        assert!(review.shell);
        assert_eq!(review.reason, Some(r#""Inspect the project.""#));
        assert_eq!(review.minutes, 5);
        assert_eq!(review.impact, SHELL_IMPACT);
        assert_eq!(review.operation, command);

        event.arguments = arguments(json!({"command":"git status","timeout_ms":2500}));
        let mut card = request(&event, label, None).unwrap();
        let call_id = "\nTool call ID: \"abc\"";
        card.detail.push_str(call_id);
        explain(&mut card, &event, None, false);
        let review = permission_sections(&card.title, &card.detail).unwrap();
        assert!(
            review
                .operation
                .starts_with("git status\n\nOther parameters:")
        );
        assert!(review.operation.contains(r#""timeout_ms": 2500"#));
        assert!(review.operation.ends_with(call_id));
        assert!(card.detail.ends_with(review.operation));
    }

    #[test]
    fn terminal_shows_the_diff_and_arguments_before_explanations() {
        let mut event = write();
        event.intent = Some("Save the note.".into());
        let mut card = request(&event, "Change", None).unwrap();
        let original = card.detail.clone();
        let start = explain(&mut card, &event, None, true);
        show_diff(&mut card.detail, "+hello", start);
        assert!(
            card.detail
                .starts_with(&format!("Local file preview\n│ +hello\n\n{original}"))
        );
        assert!(card.detail.contains("expires 5 minutes"));
        assert!(card.detail.ends_with(r#""Save the note.""#));
    }

    #[test]
    fn desktop_review_keeps_the_diff_and_leaves_hook_and_legacy_cards_intact() {
        let event = write();
        let mut card = request(&event, "Change", None).unwrap();
        assert!(permission_sections(&card.title, &card.detail).is_none());
        let original = card.detail.clone();
        let start = explain(&mut card, &event, None, false);
        show_diff(&mut card.detail, "+hello", start);
        let review = permission_sections(&card.title, &card.detail).unwrap();
        assert_eq!(review.reason, None);
        assert!(!review.shell);
        assert!(review.operation.starts_with("Local file preview\n│ +hello"));
        assert!(review.operation.ends_with(&original));
        card.detail
            .insert_str(0, &hook_header("Review this\n\nextra context"));
        assert!(permission_sections(&card.title, &card.detail).is_none());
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
        show_diff(&mut card, &diff, header.len());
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
