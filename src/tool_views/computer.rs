//! Render desktop results once, keeping screenshot bytes out of the transcript view.
use super::*;

pub(super) struct Computer;

impl ToolRenderer for Computer {
    fn activity(&self, call: &ToolCall) -> Option<String> {
        labels::activity(call)
    }

    fn render(&self, call: &ToolCall) -> Vec<String> {
        lines(call, 2, false)
    }

    fn has_expanded_details(&self, call: &ToolCall) -> bool {
        call.arguments
            .as_object()
            .is_some_and(|args| !args.is_empty())
            || has_details(call, |data| {
                items(&data["windows"]).len() > 2
                    || data["truncated"] == true
                    || more_text(&data["accessibility_tree"])
                    || data["observation"].is_object()
                    || !data["screenshot"].is_null()
            })
    }

    fn render_expanded(&self, call: &ToolCall) -> Vec<String> {
        lines(call, usize::MAX, true)
    }
}

fn lines(call: &ToolCall, limit: usize, expanded: bool) -> Vec<String> {
    let historical;
    let envelope = if let Some(data) = &call.data {
        Some(data)
    } else {
        historical = serde_json::from_str::<Value>(&call.text).ok();
        historical.as_ref()
    };
    let Some(data) = envelope.and_then(|v| v.get("data")) else {
        let mut lines = call
            .text
            .lines()
            .take(limit)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if expanded && call.arguments.as_object().is_some_and(|a| !a.is_empty()) {
            lines.push(format!(
                "Arguments: {}",
                super::fallback::json(&call.arguments, 8192)
            ));
        }
        return lines;
    };
    let mut lines = Vec::new();
    if let Some(windows) = data["windows"].as_array() {
        for window in windows.iter().take(limit) {
            lines.push(format!(
                "{} · {}",
                window["window_id"].as_str().unwrap_or_default(),
                window["title"].as_str().unwrap_or_default()
            ));
        }
        if windows.is_empty() {
            lines.push("No visible windows".into());
        }
    }
    if let Some(message) = data["message"].as_str() {
        lines.push(message.into());
    }
    let observation = data.get("observation").unwrap_or(data);
    if let Some(tree) = observation["accessibility_tree"].as_str() {
        lines.extend(
            tree.lines()
                .take(limit.saturating_sub(lines.len()))
                .map(str::to_owned),
        );
    }
    if !observation["screenshot"].is_null() {
        lines.push("Screenshot returned".into());
    }
    if observation["truncated"] == true {
        lines.push("Output truncated".into());
    }
    if expanded && call.arguments.as_object().is_some_and(|a| !a.is_empty()) {
        lines.push(format!(
            "Arguments: {}",
            super::fallback::json(&call.arguments, 8192)
        ));
    }
    lines.truncate(limit);
    lines
}
