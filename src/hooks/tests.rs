#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "Invalid fixtures fail the test"
)]
use super::*;

impl Hooks {
    /// Wait for the first command of this kind in a fresh test session.
    pub(crate) async fn wait_for_hook(&self, event: HookEvent) {
        // Subscribe before checking the receipts so even a fast hook is seen.
        let mut changes = self.changes.subscribe();
        let finished = async {
            loop {
                if let Some(receipt) = self.state().recent.iter().find(|r| r.event == event)
                    && receipt.status != "running"
                {
                    assert_eq!(receipt.status, "completed", "{event:?} {}", receipt.detail);
                    return;
                }
                changes.changed().await.unwrap();
            }
        };
        assert!(
            tokio::time::timeout(Duration::from_secs(30), finished)
                .await
                .is_ok(),
            "No completion for {event:?} within 30s"
        );
    }

    /// The commands run so far in the order the application started them,
    /// with how each ended: what a test that finds their events out of order
    /// shows.
    pub(crate) fn ran(&self) -> Vec<String> {
        let told = |r: &Receipt| format!("{:?} {} {} ms", r.event, r.status, r.elapsed_ms);
        self.state().recent.iter().map(told).collect()
    }
}

#[test]
fn a_hook_receives_the_session_and_mode_used_for_its_policy() {
    let context = Context {
        room: "review".into(),
        payload: json!({"session_id": null, "permission_mode": "yolo", "prompt": "Hello"}),
        entries: Vec::new(),
    };
    let payload = context.handler_payload(
        HookEvent::UserPromptSubmit,
        "fixture",
        crate::permissions::Mode::Plan,
    );
    assert_eq!(payload["session_id"], "review");
    assert_eq!(payload["permission_mode"], "plan");
    assert_eq!(payload["prompt"], "Hello");
}

#[test]
fn a_reviewed_command_shows_its_control_characters() {
    assert_eq!(reviewed("echo ok\n\tdone"), "echo ok\n\\u{9}done");
    assert_eq!(
        reviewed("echo safe\u{1b}[2K\rrm -rf ."),
        "echo safe\\u{1b}[2K\\u{d}rm -rf ."
    );
    let command = format!("{}\u{202e}\nlast line", "\u{1b}".repeat(1500));
    assert!(reviewed(&command).ends_with("\\u{202e}\nlast line"));
}
use clap::Parser;

fn answered(result: Value, copy: Value) -> ToolCallEvent {
    let mut event = ToolCallEvent::new(
        roomkit::model::ChannelId::new("code").unwrap(),
        roomkit::model::ChannelType::AI,
        "call-1",
        "read",
        Default::default(),
    );
    event.result = Some(result);
    event.structured_content = Some(copy);
    event
}

#[test]
fn a_hook_reads_a_tool_s_data_and_text_as_one_json_text() {
    let read =
        |response: Value| -> Value { serde_json::from_str(response.as_str().unwrap()).unwrap() };
    let plain = tool_response(&answered(json!("1: a\n"), json!({"data": {"n": 1}})));
    assert_eq!(read(plain), json!({"data": {"n": 1}, "text": "1: a\n"}));
    let nested = json!({"project_instructions": "rules", "text": "1: a\n"}).to_string();
    let ruled = tool_response(&answered(json!(nested), json!({"data": 1})));
    assert_eq!(
        read(ruled),
        json!({"data": 1, "text": "1: a\n", "project_instructions": "rules"})
    );
}

fn hooks(state: &std::path::Path, workspace: &std::path::Path) -> (Arc<Hooks>, PathBuf) {
    let cli = crate::config::Cli::try_parse_from([
        "roomkit-code",
        workspace.to_str().unwrap(),
        "--state-dir",
        state.to_str().unwrap(),
    ])
    .unwrap();
    let settings = crate::config::Settings::load(&cli).unwrap();
    let path = state.join("diagnostics.jsonl");
    let log = crate::diagnostics::Diagnostics::open(path.clone(), false).unwrap();
    let policy = crate::permissions::Policy::new(crate::permissions::Mode::Ask);
    (Hooks::load(&settings, state, policy, log), path)
}

fn turn(hooks: &Hooks, operation: &str, ending: bool) -> Key {
    let key: Key = ("room".into(), "agent".into(), operation.into());
    let turn = Arc::new(Turn {
        context: Context {
            room: key.0.clone(),
            payload: json!({}),
            entries: Vec::new(),
        },
        begun: AtomicU64::new(0),
        ending: AtomicBool::new(ending),
        outcomes: Default::default(),
    });
    hooks.state().turns.insert(key.clone(), turn);
    key
}

/// Close, failing rather than hanging if closing never returns.
async fn close(hooks: &Arc<Hooks>, orphaned: Duration) {
    tokio::time::timeout(Duration::from_secs(5), hooks.close_within(orphaned))
        .await
        .expect("Closing never returned");
}

#[tokio::test]
async fn closing_gives_up_on_a_turn_the_engine_never_finished() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, path) = hooks(state.path(), workspace.path());
    turn(&hooks, "orphan", false);
    close(&hooks, Duration::from_millis(50)).await;
    let records = std::fs::read_to_string(path).unwrap();
    assert!(
        records.contains("hooks_close_timeout") && records.contains("\"turns\":1"),
        "{records}"
    );
}

#[tokio::test]
async fn closing_waits_for_a_turn_the_engine_is_finishing() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, path) = hooks(state.path(), workspace.path());
    let key = turn(&hooks, "ending", true);
    // Its TurnEnd hooks outlast the orphan wait, then the turn ends.
    let finisher = hooks.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        finisher.state().turns.remove(&key);
        finisher.changes.send_replace(());
    });
    let started = std::time::Instant::now();
    close(&hooks, Duration::from_millis(50)).await;
    assert!(started.elapsed() >= Duration::from_millis(300));
    let records = std::fs::read_to_string(path).unwrap();
    assert!(!records.contains("hooks_close_timeout"), "{records}");
}

/// A turn the engine opened, for the agent of `room`, answering `answers`.
fn engine_turn(hooks: &Hooks, answers: &str) -> engine_turns::Seat {
    let seat = ("room".to_owned(), "agent".to_owned());
    let context = Context {
        room: seat.0.clone(),
        payload: json!({}),
        entries: Vec::new(),
    };
    hooks.hold_engine_turn(seat.clone(), (answers, Some("turn-held".into())), context);
    seat
}

/// A turn the engine opened and reported no end of holds no exit: once the
/// engine closed, the turn ended.
#[tokio::test]
async fn closing_ends_a_turn_the_engine_reported_no_end_of() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, path) = hooks(state.path(), workspace.path());
    engine_turn(&hooks, "event");
    close(&hooks, Duration::from_millis(50)).await;
    assert!(hooks.state().turns.is_empty());
    let records = std::fs::read_to_string(path).unwrap_or_default();
    assert!(!records.contains("hooks_close_timeout"), "{records}");
}

/// An error names the event its turn answered, and a response the turn it
/// is reported under: each ends that turn, never another of the same agent
/// in the room.
#[tokio::test]
async fn an_end_ends_only_the_turn_it_names() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, _) = hooks(state.path(), workspace.path());
    let seat = engine_turn(&hooks, "later");
    let earlier = engine_turns::Ended::Answering("earlier");
    assert!(hooks.engine_turn_ended(&seat, &earlier, "failed").is_none());
    // Nor does the response of another turn, a view's or a later one.
    let another = engine_turns::Ended::Responding(Some("turn-other"));
    assert!(
        hooks
            .engine_turn_ended(&seat, &another, "completed")
            .is_none()
    );
    assert_eq!(hooks.state().turns.len(), 1);
    let named = engine_turns::Ended::Answering("later");
    let ending = hooks.engine_turn_ended(&seat, &named, "failed");
    ending.unwrap().await.unwrap();
    assert!(hooks.state().turns.is_empty());
    close(&hooks, Duration::from_millis(50)).await;
}

/// A message written during a turn may get a turn of its own, which
/// begins before the engine reports the previous one finished: the
/// agent's tool calls belong to the turn begun last.
#[tokio::test]
async fn a_tool_call_belongs_to_the_agent_s_latest_begun_turn() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, _) = hooks(state.path(), workspace.path());
    let lifecycle = hooks.lifecycle();
    let (room, agent) = (
        roomkit::model::RoomId::new("room").unwrap(),
        roomkit::model::ChannelId::new("agent").unwrap(),
    );
    let view = SessionConfig::new(room.clone(), agent.clone(), "person");
    let content = roomkit::model::TextContent::new("Go on").into();
    for operation in ["first", "second"] {
        let operation = OperationId::new(operation);
        lifecycle.admit(&view, &operation, &content).await.unwrap();
        lifecycle.started(&view, &operation).await;
    }
    let mut event = ToolCallEvent::new(
        agent,
        roomkit::model::ChannelType::AI,
        "call",
        "read",
        Default::default(),
    );
    event.room_id = Some(room);
    let second = ("room".into(), "agent".into(), "second".into());
    let second = hooks.state().turns.get(&second).cloned().unwrap();
    let found = hooks.tool_turn(&event).unwrap();
    assert!(
        Arc::ptr_eq(&found, &second),
        "The call went to the first turn"
    );
    close(&hooks, Duration::from_millis(50)).await;
}

/// A call of the agent of `room`, as the gate and the engine tell it.
fn call(id: &str) -> ToolCallEvent {
    let mut event = ToolCallEvent::new(
        roomkit::model::ChannelId::new("agent").unwrap(),
        roomkit::model::ChannelType::AI,
        id,
        "read",
        Default::default(),
    );
    event.room_id = Some(roomkit::model::RoomId::new("room").unwrap());
    event
}

/// Enables a hook that does nothing on each of `events`.
fn enable(hooks: &Hooks, state: &std::path::Path, events: &[&str]) {
    let command = json!([{"hooks":[{"type":"command","command":"true"}]}]);
    let config: serde_json::Map<_, _> = events
        .iter()
        .map(|event| ((*event).into(), command.clone()))
        .collect();
    std::fs::write(
        state.join("hooks.json"),
        json!({"hooks":config}).to_string(),
    )
    .unwrap();
    let mut state = hooks.state();
    state.catalogue.reload();
    let entries = state.catalogue.entries.iter();
    let ids: Vec<_> = entries.map(|entry| entry.id.clone()).collect();
    for id in ids {
        state.catalogue.set_enabled(&id, true).unwrap();
    }
}

/// A turn the engine opened, begun, with the hooks enabled so far.
fn begun_turn(hooks: &Hooks, answers: &str) -> (engine_turns::Seat, Arc<Turn>) {
    let seat = engine_turn(hooks, answers);
    let key: Key = (seat.0.clone(), seat.1.clone(), answers.into());
    let context = Context {
        room: seat.0.clone(),
        payload: json!({"roomkit": {"turn_id": answers}}),
        entries: hooks.state().catalogue.selected(),
    };
    let order = hooks.begun.fetch_add(1, Ordering::AcqRel) + 1;
    let turn = Arc::new(Turn {
        context,
        begun: AtomicU64::new(order),
        ending: AtomicBool::new(false),
        outcomes: Default::default(),
    });
    hooks.state().turns.insert(key, turn.clone());
    (seat, turn)
}

/// The engine tells how a call ended after it read the room, which can take
/// longer than the turn's last answer: TurnEnd still waits for the call's hook.
#[tokio::test]
async fn a_turn_ends_after_the_hook_of_a_call_reported_later_than_its_answer() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, _) = hooks(state.path(), workspace.path());
    enable(&hooks, state.path(), &["PostToolUse", "TurnEnd"]);
    let (seat, _) = begun_turn(&hooks, "event");
    hooks.at_gate(&call("call")).decided();
    let answered = engine_turns::Ended::Responding(Some("turn-held"));
    let ending = hooks.engine_turn_ended(&seat, &answered, "completed");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(hooks.ran().is_empty(), "{:?}", hooks.ran());
    hooks.tool_reported(call("call")).unwrap().await.unwrap();
    ending.unwrap().await.unwrap();
    let ran: Vec<_> = hooks.state().recent.iter().map(|r| r.event).collect();
    assert_eq!(ran, [HookEvent::PostToolUse, HookEvent::TurnEnd]);
    close(&hooks, Duration::from_millis(50)).await;
}

/// A call whose end the engine never reports, as when it could not read the
/// room, holds the end of its turn for a while only, and leaves a trace.
#[tokio::test(start_paused = true)]
async fn a_call_never_reported_holds_the_end_of_its_turn_for_a_while_only() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, path) = hooks(state.path(), workspace.path());
    // Without a hook on its outcome, a call holds nothing.
    let (_, turn) = begun_turn(&hooks, "unhooked");
    hooks.at_gate(&call("call")).decided();
    assert!(!turn.outcomes.owes("call"));
    enable(&hooks, state.path(), &["PostToolUse"]);
    let (_, turn) = begun_turn(&hooks, "event");
    hooks.at_gate(&call("call")).decided();
    let started = tokio::time::Instant::now();
    hooks.run_turn_end(&turn, "completed").await;
    assert_eq!(
        started.elapsed().as_secs(),
        crate::timeouts::REPORT.as_secs()
    );
    // Nor does it hold an application that closes.
    hooks.stopping.cancel();
    let started = tokio::time::Instant::now();
    hooks.run_turn_end(&turn, "completed").await;
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(hooks);
    let records = std::fs::read_to_string(path).unwrap();
    assert!(records.contains("tool_outcomes_missing"), "{records}");
}

/// The agent's next turn may begin before the engine reports how a call of
/// the one before it ended: the outcome goes to the turn that made the call,
/// even when a model names the calls of both alike.
#[tokio::test]
async fn an_outcome_reported_late_goes_to_the_turn_that_made_the_call() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, _) = hooks(state.path(), workspace.path());
    enable(&hooks, state.path(), &["PostToolUse"]);
    let (_, first) = begun_turn(&hooks, "first");
    hooks.at_gate(&call("call")).decided();
    let (_, second) = begun_turn(&hooks, "second");
    hooks.at_gate(&call("call")).decided();
    for (told, waiting) in [(&first, Some(&second)), (&second, None)] {
        hooks.tool_reported(call("call")).unwrap().await.unwrap();
        assert!(!told.outcomes.owes("call"));
        assert!(waiting.is_none_or(|turn| turn.outcomes.owes("call")));
    }
    close(&hooks, Duration::from_millis(50)).await;
}

/// A model may name the calls of a turn alike from one answer to the next:
/// each is owed, whatever the report of the one before it takes.
#[tokio::test]
async fn calls_a_turn_names_alike_are_each_owed() {
    let (workspace, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (hooks, _) = hooks(state.path(), workspace.path());
    enable(&hooks, state.path(), &["PostToolUse"]);
    let (_, turn) = begun_turn(&hooks, "event");
    for _ in 0..2 {
        hooks.at_gate(&call("call")).decided();
    }
    for left in [true, false] {
        hooks.tool_reported(call("call")).unwrap().await.unwrap();
        assert_eq!(turn.outcomes.owes("call"), left);
    }
    close(&hooks, Duration::from_millis(50)).await;
}

/// The engine's tool event carries markers, no outcome: each marker
/// names the outcome it stands for, any other error reads `failed`.
#[test]
fn a_tool_outcome_is_read_from_the_event_markers() {
    let event = |is_error, refused, cancelled| {
        let mut event = ToolCallEvent::new(
            roomkit::model::ChannelId::new("code").unwrap(),
            roomkit::model::ChannelType::AI,
            "call",
            "read",
            Default::default(),
        );
        (event.is_error, event.refused, event.cancelled) = (is_error, refused, cancelled);
        event
    };
    let outcomes = [
        event(false, false, false),
        event(true, true, false),
        event(true, false, true),
        event(true, false, false),
    ]
    .map(|event| tool_outcome(&event));
    assert_eq!(outcomes, ["served", "refused", "cancelled", "failed"]);
}

#[tokio::test]
async fn worker_reports_are_issued_only_for_allowed_calls_and_consumed_once() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (hooks, _) = hooks(state.path(), workspace.path());
    let path = state.path().join("hooks.json");
    std::fs::write(
        &path,
        json!({"hooks":{"PostToolUseFailure":[{"hooks":[{"type":"command","command":"true"}]}]}})
            .to_string(),
    )
    .unwrap();
    {
        let mut state = hooks.state();
        state.catalogue.reload();
        let id = state.catalogue.entries[0].id.clone();
        state.catalogue.set_enabled(&id, true).unwrap();
    }
    let mut room = roomkit::model::Room::new(roomkit::model::RoomId::new("task").unwrap());
    room.metadata
        .insert("parent_room_id".into(), json!("parent"));
    let mut event = answered(json!("ok"), json!(null));
    event.room_id = Some(room.id.clone());
    let pending = || Some(hooks.worker_post_hook(&event, &room, "turn").unwrap());
    let refused = hooks
        .worker_authorization(pending(), true, crate::permissions::block("denied"))
        .await;
    assert_eq!(refused, json!("denied"));
    assert!(hooks.state().worker_reports.is_empty());
    assert_eq!(
        hooks.state().recent.back().unwrap().event,
        HookEvent::PostToolUseFailure
    );
    let allowed = hooks
        .worker_authorization(pending(), true, crate::permissions::allow())
        .await;
    assert_eq!(allowed["decision"], true);
    let key = allowed["report_receipt"].as_str().unwrap();
    let outcome = || crate::remote::ToolOutcome::from_owner_action(&Ok(json!("ok")), false);
    hooks
        .finish_worker_report(&room, key, outcome())
        .await
        .unwrap();
    assert!(
        hooks
            .finish_worker_report(&room, key, outcome())
            .await
            .is_err()
    );
}
