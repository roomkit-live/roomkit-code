//! Readable incident reports built from the private, classified audit records.
use super::*;
use roomkit_tui::protocol::{
    PanelDetail, PanelSection as Section, SettingRole, SidebarTone as Tone,
};

fn ago(record: &Value, now: u64) -> String {
    let Some(time) = record["timestamp_ms"].as_u64() else {
        return "Time unavailable".into();
    };
    let relative = match now.saturating_sub(time) / 1000 {
        0..=59 => "Less than a minute ago".into(),
        sec @ 60..=3599 => format!("{} min ago", sec / 60),
        sec @ 3600..=86399 => format!("{} h ago", sec / 3600),
        sec => format!("{} days ago", sec / 86400),
    };
    i64::try_from(time)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(
            || relative.clone(),
            |date| format!("{} · {relative}", date.strftime("%Y-%m-%d %H:%M:%S UTC")),
        )
}

fn incident(r: &Value) -> bool {
    let event = r["event"].as_str().unwrap_or_default();
    r["summary"].is_string()
        || event.ends_with("_failed")
        || event.ends_with("_timeout")
        || matches!(
            event,
            "panic"
                | "local_generation_incomplete"
                | "conversation_settings_unread"
                | "agent_left_outdated"
                | "compaction_over_capacity"
        )
        || matches!(r["outcome"].as_str(), Some("failed" | "error" | "refused"))
        || (event == "mcp_connection"
            && r["status"].as_str().is_some_and(|s| {
                !matches!(s, "Connected" | "Disconnected") && !s.starts_with("Connection cancelled")
            }))
}

fn event_name(record: &Value) -> String {
    let event = record["event"].as_str().unwrap_or("event");
    let mut words = event.replace('_', " ");
    if let Some(c) = words.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    words
}

fn detail(record: &Value, now: u64, room: &str) -> Section {
    let scope = match record["room"].as_str() {
        Some(id) if id == room => "This conversation",
        Some(_) => "Other conversation",
        None => "Application",
    };
    let mut lines = vec![
        PanelDetail::new("When", ago(record, now)),
        PanelDetail::new("Scope", scope),
    ];
    if let Some(summary) = record["summary"].as_str() {
        lines.push(PanelDetail::new("Summary", summary));
    }
    for (key, label) in [
        ("code", "Diagnostic code"),
        ("http_status", "HTTP status"),
        ("stage", "Stage"),
        ("tool", "Tool"),
        ("outcome", "Outcome"),
        ("status", "Status"),
        ("server", "Server"),
        ("kind", "Kind"),
        ("request_tokens", "Request tokens"),
        ("context_capacity", "Context capacity"),
        ("timeout_seconds", "Timeout (seconds)"),
        ("turn_ms", "Turn (ms)"),
        ("generation_ms", "Model generation (ms)"),
        ("handlers", "Measured calls"),
        ("peak_tools", "Peak concurrent tools"),
        ("batch_ms", "First tool to last (ms)"),
        ("tool_active_ms", "Tool execution (ms)"),
        ("process_wait_ms", "Process wait only (ms)"),
    ] {
        let value = &record[key];
        if let Some(v) = value.as_str() {
            lines.push(PanelDetail::new(label, v));
        } else if value.is_number() {
            lines.push(PanelDetail::new(label, value.to_string()));
        }
    }
    let event = record["event"].as_str().unwrap_or_default();
    if !record["summary"].is_string() && incident(record) {
        let guidance = match event {
            "mcp_connection" => {
                "Open MCP servers and inspect the connection status before reconnecting."
            }
            "tool_finished" => "Inspect the tool call and its result in the conversation.",
            "panic" => {
                "Keep the technical report and the steps that triggered this internal error."
            }
            _ => "Open the activity around this event to see which operation preceded it.",
        };
        lines.push(PanelDetail::new("Next step", guidance));
    }
    Section::from_details(event_name(record), lines).with_tone(if incident(record) {
        Tone::Warning
    } else {
        Tone::Neutral
    })
}

fn storage(log: &Diagnostics, lost: bool) -> Section {
    let accessible = crate::sync::blocking(|| {
        crate::storage::open_regular(&log.path, OpenOptions::new().append(true)).is_ok()
    });
    let (state, tone) = if lost {
        (
            "WRITE FAILED · some records may be missing from disk. Check available space and the log directory permissions.",
            Tone::Error,
        )
    } else if !accessible {
        (
            "Cannot open the current log for append. Check that the file exists and its directory is writable.",
            Tone::Error,
        )
    } else {
        ("The current log opens for append.", Tone::Success)
    };
    Section::from_details(
        "Diagnostic storage",
        vec![
            PanelDetail::new("Status", state),
            PanelDetail::new("Log file", log.path.display().to_string()).mono(),
        ],
    )
    .with_tone(tone)
}

fn session(current: &SessionConfig) -> Section {
    let mut lines = vec![PanelDetail::new("Conversation", &current.title)];
    let label = current
        .actor_names
        .iter()
        .find(|(id, _)| id.as_str() == current.agent.as_str())
        .map_or(current.agent.as_str(), |(_, name)| name);
    lines.push(PanelDetail::new("Agent", label));
    if let Some(m) = &current.model {
        lines.push(PanelDetail::new(
            "Model",
            format!("{} · {}", m.provider, m.model),
        ));
    }
    if let Some(capacity) = current.context_capacity {
        lines.push(PanelDetail::new(
            "Context capacity",
            format!("{capacity} tokens"),
        ));
    }
    let tone = if current.submission_error.is_some() {
        lines.push(PanelDetail::new("Status", "Message submission is unavailable. Check the selected agent, model and provider in settings."));
        Tone::Warning
    } else {
        Tone::Neutral
    };
    Section::from_details("Session configuration", lines).with_tone(tone)
}

/// Only records from earlier processes explicitly attributed to this room enter its history.
fn history(log: &Diagnostics, room: &str) -> (Vec<Value>, bool) {
    let mut events = VecDeque::new();
    let mut incomplete = false;
    for path in [log.path.with_extension("previous.jsonl"), log.path.clone()] {
        let file = match crate::storage::open_regular(&path, OpenOptions::new().read(true)) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        let Ok(bytes) = crate::storage::read_limited(file, LIMIT) else {
            incomplete = true;
            continue;
        };
        for line in bytes.split(|c| *c == b'\n').filter(|l| !l.is_empty()) {
            let Ok(r) = serde_json::from_slice::<Value>(line) else {
                incomplete = true;
                continue;
            };
            if r["room"].as_str() == Some(room)
                && r["instance"].as_str().is_some_and(|v| v != log.instance)
                && incident(&r)
            {
                if events.len() == 20 {
                    events.pop_front();
                }
                events.push_back(r);
            }
        }
    }
    (events.into_iter().rev().collect(), incomplete)
}

fn overview(
    log: &Diagnostics,
    current: &SessionConfig,
    recent: &[String],
    lost: bool,
    now: u64,
) -> Vec<Section> {
    let room = current.room.as_str();
    let records: Vec<Value> = recent
        .iter()
        .filter_map(|s| serde_json::from_str(s).ok())
        .filter(|r: &Value| r["room"].as_str().is_none_or(|id| id == room))
        .collect();
    let issues: Vec<_> = records.iter().filter(|r| incident(r)).collect();
    let mut sections = Vec::new();
    if issues.is_empty() {
        sections.push(Section::new("No recent incidents recorded","The retained events for this conversation and the application contain no recorded failures. For a problem before restart, open Previous runs."));
    } else {
        sections.push(
            Section::new(
                format!(
                    "{} recent incident{}",
                    issues.len(),
                    if issues.len() == 1 { "" } else { "s" }
                ),
                "This conversation and application-wide events, newest first.",
            )
            .with_tone(Tone::Warning),
        );
        sections.extend(issues.into_iter().take(5).map(|r| detail(r, now, room)));
    }
    if let Some(note) = log.panic_notice() {
        sections.push(Section::new("Internal errors", note).with_tone(Tone::Error));
    }
    if let Some(record) = records
        .iter()
        .find(|r| r["event"] == "turn_timing" && r["agent"] == current.agent.as_str())
    {
        sections.push(detail(record, now, room));
    }
    sections.push(storage(log, lost));
    sections.push(session(current));
    let generation = recent
        .iter()
        .find_map(|line| local::generation_heading(line, room))
        .unwrap_or_default();
    let local = log.local.heading(room);
    if !(generation.is_empty() && local.is_empty()) {
        sections.push(Section::new(
            "Local inference",
            format!("{generation}{local}").trim(),
        ));
    }
    sections
}

pub(super) fn panel(log: &Diagnostics, current: &SessionConfig, action: &str) -> CommandResult {
    let (recent, lost) = {
        let (s, _mark) = log.locked();
        (
            s.recent.iter().rev().cloned().collect::<Vec<_>>(),
            s.storage_failed(),
        )
    };
    let room = current.room.as_str();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let (page, sections) = match action {
        "history" => {
            let (records, incomplete) = crate::sync::blocking(|| history(log, room));
            let mut sections: Vec<_> = records.iter().map(|r| detail(r, now, room)).collect();
            if incomplete {
                sections.push(
                    Section::new(
                        "Partial history",
                        "At least one retained log or record could not be read.",
                    )
                    .with_tone(Tone::Warning),
                );
            }
            if sections.is_empty() {
                sections.push(Section::new("No earlier incidents found","No matching incident for this conversation was found in the two retained log files."));
            }
            ("Previous runs", sections)
        }
        "activity" => (
            "Application activity",
            recent
                .iter()
                .take(20)
                .filter_map(|l| serde_json::from_str(l).ok())
                .map(|r| detail(&r, now, room))
                .collect(),
        ),
        "technical" => (
            "Technical details",
            vec![
                Section::from_details(
                    "Build",
                    vec![
                        PanelDetail::new("Version", env!("CARGO_PKG_VERSION")),
                        PanelDetail::new("Target", env!("ROOMKIT_BUILD_TARGET")).mono(),
                        PanelDetail::new(
                            "Debug logging",
                            if log.debug { "enabled" } else { "disabled" },
                        ),
                        PanelDetail::new("Instance", &log.instance).mono(),
                    ],
                ),
                storage(log, lost),
                Section::new(
                    "Recent records",
                    recent
                        .iter()
                        .take(20)
                        .map(|l| l.trim_end())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
            ],
        ),
        _ => ("Overview", overview(log, current, &recent, lost, now)),
    };
    render(current, page, sections)
}

pub(super) fn render(
    current: &SessionConfig,
    page: &str,
    mut sections: Vec<Section>,
) -> CommandResult {
    let room = current.room.as_str();
    // Keep both representations within the panel budget, including long technical records.
    let mut remaining = 60_000_usize;
    for section in &mut sections {
        section
            .title
            .truncate(section.title.floor_char_boundary(240));
        remaining = remaining.saturating_sub(section.title.len() + 4);
        let cap = remaining.min(if page == "Technical details" {
            48_000
        } else {
            2048
        });
        if section.body.len() > cap {
            section.details.clear();
            section
                .body
                .truncate(section.body.floor_char_boundary(cap.saturating_sub(3)));
            section.body.push('…');
        }
        remaining = remaining.saturating_sub(section.body.len());
    }
    let title = format!("Diagnostics · {page}");
    let body = sections
        .iter()
        .map(|s| format!("{}\n{}", s.title, s.body))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut actions = Vec::new();
    for (value, label) in [
        ("refresh", "Overview"),
        ("checks", "Run local checks"),
        ("history", "Previous runs"),
        ("activity", "Application activity"),
        ("technical", "Technical details"),
    ] {
        if label != page {
            actions.push(Choice::new(value, label).with_setting("", SettingRole::Toolbar, ""));
        }
    }
    let refresh = match page {
        "Previous runs" => "history",
        "Technical details" => "technical",
        "Application activity" => "activity",
        "Run local checks" => "checks",
        _ => "refresh",
    };
    actions.push(Choice::new(refresh, "Refresh").with_setting("", SettingRole::Toolbar, ""));
    CommandResult::Events(vec![Event::Panel {
        conversation: room.into(),
        panel: PanelSpec::new(uuid::Uuid::new_v4().to_string(), "diagnostics", title, body)
            .with_actions(actions)
            .with_sections(sections)
            .with_dismiss("dismiss"),
    }])
}
