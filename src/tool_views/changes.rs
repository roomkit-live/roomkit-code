//! Concrete outcomes stay distinct from tool-call completion.

use roomkit_tools_fs::{DiffLineKind, DiffResult, EditResult, PatchResult};
use roomkit_tools_process::ShellResult;
use roomkit_tui::{
    protocol::ToolCall,
    render::{Line, Span, Tone, ToolRenderer},
};

use super::{has_details, items, more_text, output};
use serde_json::Value;
use std::borrow::Cow;

// Display projection accepts historical writes predating directory reporting.
#[derive(serde::Deserialize)]
struct WriteResult {
    path: String,
    created: bool,
    changed: bool,
    bytes_written: usize,
    #[serde(default)]
    created_directories: Vec<String>,
}

pub(super) struct Changes;

impl ToolRenderer for Changes {
    fn activity(&self, call: &ToolCall) -> Option<String> {
        super::labels::activity(call)
    }

    fn has_expanded_details(&self, call: &ToolCall) -> bool {
        has_details(call, |data| match call.name.as_str() {
            "write" => more_text(&call.arguments["content"]),
            "edit" => {
                more_text(&call.arguments["old_text"]) || more_text(&call.arguments["new_text"])
            }
            "shell" | crate::names::RUN_TESTS => {
                more_text(&data["stdout"]["text"]) || more_text(&data["stderr"]["text"])
            }
            "diff" => diff_line_count(data) > 2,
            "patch" => {
                let previews = items(&data["previews"]);
                previews.len() > 2
                    || previews
                        .iter()
                        .map(|p| diff_line_count(&p["diff"]))
                        .sum::<usize>()
                        > 2
                    || (!data["failure"].is_null() && items(&data["applied"]).len() > 2)
            }
            _ => false,
        })
    }

    fn render(&self, call: &ToolCall) -> Vec<String> {
        self.render_styled(call, false)
            .into_iter()
            .map(|line| line.into_iter().map(|span| span.text).collect())
            .collect()
    }

    fn render_styled(&self, call: &ToolCall, expanded: bool) -> Vec<Line> {
        let mut lines = Vec::new();
        let limit = if expanded { 96 } else { 2 };
        if let Some(outcome) = file_operation(call) {
            return vec![vec![Span::new(outcome, Tone::Success)]];
        }
        if call.name == "write"
            && let Some(result) = output::<WriteResult>(call)
        {
            lines.push(vec![
                Span::new(&result.path, Tone::Code),
                Span::new(
                    format!(
                        " · {} · {} bytes",
                        if result.created {
                            "created"
                        } else if result.changed {
                            "updated"
                        } else {
                            "unchanged"
                        },
                        result.bytes_written
                    ),
                    Tone::Success,
                ),
            ]);
            if !result.created_directories.is_empty() {
                lines.push(vec![Span::new(
                    format!(
                        "Created directories: {}",
                        result.created_directories.join(", ")
                    ),
                    Tone::Muted,
                )]);
            }
            excerpt(
                &mut lines,
                argument(call, "content"),
                "+ ",
                Tone::Success,
                limit,
            );
        } else if call.name == "edit"
            && let Some(result) = output::<EditResult>(call)
        {
            lines.push(vec![
                Span::new(&result.path, Tone::Code),
                Span::new(
                    format!(
                        " · {} replacement(s) · {}",
                        result.replacements,
                        if result.changed {
                            "updated"
                        } else {
                            "unchanged"
                        }
                    ),
                    Tone::Success,
                ),
            ]);
            excerpt(
                &mut lines,
                argument(call, "old_text"),
                "− ",
                Tone::Error,
                limit,
            );
            excerpt(
                &mut lines,
                argument(call, "new_text"),
                "+ ",
                Tone::Success,
                limit,
            );
        } else if call.name == "diff"
            && let Some(result) = output::<DiffResult>(call)
        {
            lines.push(vec![Span::new(
                format!(
                    "{} → {}",
                    argument(call, "old_path"),
                    argument(call, "new_path")
                ),
                Tone::Code,
            )]);
            diff(&mut lines, &result, limit);
        } else if call.name == "patch"
            && let Some(result) = output::<PatchResult>(call)
        {
            patch(&mut lines, &result, limit);
        } else if matches!(call.name.as_str(), "shell" | crate::names::RUN_TESTS)
            && let Some(result) = output::<ShellResult>(call)
        {
            command_details(&mut lines, call, &result, limit);
        } else {
            return super::fallback::render(call);
        }
        lines
    }
}

fn file_operation(call: &ToolCall) -> Option<String> {
    use super::labels::literal;
    use roomkit_tools_fs::{CopyResult, MakeDirectoryResult, MoveResult, TrashResult};
    match call.name.as_str() {
        "move" => {
            let result = output::<MoveResult>(call)?;
            Some(format!(
                "Moved {} → {}",
                literal(&result.source),
                literal(&result.destination)
            ))
        }
        "copy" => {
            let result = output::<CopyResult>(call)?;
            Some(format!(
                "Copied {} → {} · {} bytes",
                literal(&result.source),
                literal(&result.destination),
                result.bytes
            ))
        }
        "make_directory" => {
            let result = output::<MakeDirectoryResult>(call)?;
            let status = if result.created {
                "Created directory"
            } else {
                "Directory already exists"
            };
            Some(format!("{status} · {}", literal(&result.path)))
        }
        "trash" => {
            let result = output::<TrashResult>(call)?;
            Some(format!("Moved {} to the trash", literal(&result.path)))
        }
        _ => None,
    }
}

fn patch(lines: &mut Vec<Line>, result: &PatchResult, limit: usize) {
    let label = if result.dry_run {
        "Preview only · no files changed"
    } else if result.completed {
        "Patch applied"
    } else {
        "Patch partially applied · inspect committed effects"
    };
    lines.push(vec![Span::new(
        format!("{label} · {} effects", result.applied.len()),
        if result.completed {
            Tone::Success
        } else {
            Tone::Warning
        },
    )]);
    let mut diff_budget = limit;
    for change in result.previews.iter().take(limit) {
        lines.push(vec![Span::new(
            format!(
                "{:?} {}{}",
                change.operation,
                change.path,
                change
                    .to
                    .as_ref()
                    .map(|to| format!(" → {to}"))
                    .unwrap_or_default()
            ),
            Tone::Code,
        )]);
        diff_budget -= diff(lines, &change.diff, diff_budget);
    }
    if result.previews.len() > limit {
        lines.push(vec![Span::new(
            format!("… {} more file previews", result.previews.len() - limit),
            Tone::Muted,
        )]);
    }
    if let Some(failure) = &result.failure {
        lines.push(vec![Span::new(
            format!("Failed operation {}: {}", failure.index, failure.message),
            Tone::Error,
        )]);
        for effect in result.applied.iter().take(limit) {
            lines.push(vec![Span::new(
                format!("Committed: {:?} {}", effect.operation, effect.path),
                Tone::Warning,
            )]);
        }
        if result.applied.len() > limit {
            lines.push(vec![Span::new(
                format!("… {} more committed effects", result.applied.len() - limit),
                Tone::Warning,
            )]);
        }
    }
}

fn argument<'a>(call: &'a ToolCall, name: &str) -> &'a str {
    call.arguments
        .get(name)
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
}

fn diff_line_count(data: &Value) -> usize {
    items(&data["hunks"])
        .iter()
        .map(|h| items(&h["lines"]).len())
        .sum()
}

pub(super) fn preview_line(line: &str) -> Cow<'_, str> {
    const MAX_BYTES: usize = 2_048;
    if line.len() <= MAX_BYTES {
        return Cow::Borrowed(line);
    }
    let end = line.floor_char_boundary(MAX_BYTES - '…'.len_utf8());
    Cow::Owned(format!("{}…", &line[..end]))
}

pub(super) fn excerpt(lines: &mut Vec<Line>, text: &str, prefix: &str, tone: Tone, limit: usize) {
    let mut source = text.lines();
    for line in source.by_ref().take(limit) {
        lines.push(vec![Span::new(
            format!("{prefix}{}", preview_line(line)),
            tone,
        )]);
    }
    let omitted = source.count();
    if omitted > 0 {
        lines.push(vec![Span::new(
            format!("… {omitted} more lines"),
            Tone::Muted,
        )]);
    }
}

fn diff(lines: &mut Vec<Line>, diff: &DiffResult, limit: usize) -> usize {
    lines.push(vec![
        Span::new(format!("+{}", diff.additions), Tone::Success),
        Span::new(format!(" −{}", diff.deletions), Tone::Error),
    ]);
    let mut rendered = 0;
    for line in diff.hunks.iter().flat_map(|hunk| &hunk.lines).take(limit) {
        rendered += 1;
        let (prefix, tone) = match line.kind {
            DiffLineKind::Added => ("+", Tone::Success),
            DiffLineKind::Removed => ("−", Tone::Error),
            DiffLineKind::Context => (" ", Tone::Muted),
        };
        lines.push(vec![Span::new(
            format!(
                "{prefix} {}",
                preview_line(line.text.trim_end_matches(['\r', '\n']))
            ),
            tone,
        )]);
    }
    let omitted = diff
        .hunks
        .iter()
        .map(|hunk| hunk.lines.len())
        .sum::<usize>()
        .saturating_sub(limit);
    if omitted > 0 {
        lines.push(vec![Span::new(
            format!("… {omitted} more diff lines"),
            Tone::Muted,
        )]);
    }
    rendered
}

fn command_details(lines: &mut Vec<Line>, call: &ToolCall, result: &ShellResult, limit: usize) {
    let status = shell_status(result);
    if call.name == crate::names::RUN_TESTS {
        if let Some(cmd) = super::labels::test_command(call) {
            lines.push(vec![Span::new(cmd, Tone::Code)]);
        }
        // The trusted first line carries the runner verdict and elapsed time.
        if let Some(header) = call.text.lines().next() {
            lines.push(vec![Span::new(header, status.tone)]);
        } else {
            lines.push(vec![status]);
        }
    } else {
        lines.push(vec![Span::new(
            format!("$ {}", super::labels::literal(argument(call, "command"))),
            Tone::Code,
        )]);
        lines.push(vec![status]);
    }
    lines.push(vec![Span::new(
        format!("cwd: {}", super::labels::literal(&result.cwd)),
        Tone::Muted,
    )]);
    // Keep recovery handles in the preview before potentially long output.
    for (name, captured) in [("stdout", &result.stdout), ("stderr", &result.stderr)] {
        if let Some(archive) = &captured.archive {
            super::processes::archive(lines, name, archive);
        }
    }
    for (name, captured, tone) in [
        ("stdout", &result.stdout, Tone::Text),
        ("stderr", &result.stderr, Tone::Warning),
    ] {
        if !captured.text.is_empty() {
            lines.push(vec![Span::new(name, Tone::Muted)]);
            excerpt(lines, &captured.text, "", tone, limit);
        }
        if captured.truncated {
            lines.push(vec![Span::new(
                format!("{name}: {} bytes omitted", captured.omitted_bytes),
                Tone::Warning,
            )]);
        }
    }
}

/// How a shell command ended. One that runs on in the background as a
/// process has not ended: it has no exit code and its output is not whole
/// yet, which is no failure.
fn shell_status(result: &ShellResult) -> Span {
    if let Some(process) = &result.process_id {
        return Span::new(
            format!("running in the background as {process}"),
            Tone::Muted,
        );
    }
    let success = result.exit_code == Some(0) && !result.timed_out && result.output_complete;
    let code = result
        .exit_code
        .map_or_else(|| "unknown".into(), |code| code.to_string());
    let signal = result
        .signal
        .map(|signal| format!(" · signal {signal}"))
        .unwrap_or_default();
    let timed_out = if result.timed_out {
        " · timed out"
    } else {
        ""
    };
    let incomplete = if result.output_complete {
        ""
    } else {
        " · incomplete output"
    };
    Span::new(
        format!("exit {code}{signal}{timed_out}{incomplete}"),
        if success {
            Tone::Success
        } else {
            Tone::Warning
        },
    )
}
