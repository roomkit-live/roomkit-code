//! Invalidate file observations by the paths that actually changed. The engine
//! invalidates by tool name, which would also discard unrelated scoped rules.
use roomkit::model::ToolCallOutcome;
use roomkit_ai::{
    AiContentPart, AiContext, AiMessageContent, AiRole, ToolResult, execution::STALE_TOOL_RESULT,
};
use serde_json::Value;
use std::{borrow::Cow, collections::HashSet, path::Path};

/// Only this turn carries the native tools' structured reports. Walk backwards
/// so a read ordered after a write remains fresh, even in the same round.
pub(crate) fn refresh_observations(request: &mut Cow<'_, AiContext>) {
    let mut changes = HashSet::new();
    let mut stale = Vec::new();
    for (m, message) in request.messages.iter().enumerate().rev() {
        if message.role != AiRole::Tool {
            continue;
        }
        let AiMessageContent::Parts(parts) = &message.content else {
            continue;
        };
        for (p, part) in parts.iter().enumerate().rev() {
            let AiContentPart::ToolResult(result) = part else {
                continue;
            };
            if result.outcome != Some(ToolCallOutcome::Served) {
                continue;
            }
            let Some(data) = result
                .structured_content
                .as_ref()
                .and_then(|v| v.get("data"))
            else {
                continue;
            };
            if !changes.is_empty() && affected(&result.name, data, &changes) {
                stale.push((m, p));
            }
            for effect in super::tools::reported(&result.name, data).0 {
                changes.insert(effect.path);
            }
        }
    }
    for (m, p) in stale {
        if let AiMessageContent::Parts(parts) = &mut request.to_mut().messages[m].content
            && let AiContentPart::ToolResult(result) = &mut parts[p]
        {
            result.result = obsolete(&result.as_text());
            result.structured_content = None;
        }
    }
}

fn affected(name: &str, data: &Value, changes: &HashSet<String>) -> bool {
    let affected_path = |key: &str, subtree: bool| {
        data[key].as_str().is_some_and(|path| {
            let path = Path::new(path);
            changes.iter().any(|change| {
                let changed = Path::new(change);
                path == changed
                    || (change.ends_with('/') && path.starts_with(changed))
                    || (subtree && (path == Path::new(".") || changed.starts_with(path)))
            })
        })
    };
    match name {
        "read" | "code_outline" => affected_path("path", false),
        "diff" => affected_path("old_path", false) || affected_path("new_path", false),
        "list" | "glob" | "grep" => affected_path("path", true),
        _ => false,
    }
}

/// The native middleware puts scoped rules first and sends a snapshot only
/// once. Preserve that field when replacing the observation. Stored-result
/// previews may contain a truncated envelope. Keep their retrieval handle.
fn obsolete(text: &str) -> ToolResult {
    if text.starts_with('{')
        && let Ok(mut value) = serde_json::from_str::<Value>(text)
        && value
            .get("project_instructions")
            .is_some_and(Value::is_string)
        && value.get("text").is_some_and(Value::is_string)
    {
        value["text"] = Value::String(STALE_TOOL_RESULT.to_owned());
        return ToolResult::Text(value.to_string());
    }
    if text.starts_with(roomkit_core::rules::transcript::EVICTION_PLACEHOLDER_PREFIX) {
        return ToolResult::Text(format!("{STALE_TOOL_RESULT}\nEarlier observation:\n{text}"));
    }
    ToolResult::Text(STALE_TOOL_RESULT.to_owned())
}
