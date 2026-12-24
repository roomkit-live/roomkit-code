#![expect(
    clippy::unwrap_used,
    reason = "Failures on temporary repositories and memory calls fail the test"
)]
use super::*;
use crate::resolve::Resolve as _;
use roomkit_ai::{
    AiContentPart, AiContext, AiMessage, AiMessageContent, AiRole, AiToolResultPart, Tool,
    memory::estimate_context_tokens,
};
use roomkit_tools_memory::MemoryInput;
use serde_json::json;

fn git(path: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn memory_scope_follows_git_worktrees_and_keeps_separate_projects_apart() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("one");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ],
    );
    git(&repo, &["worktree", "add", "--detach", "../two", "HEAD"]);
    std::fs::create_dir(repo.join("sub")).unwrap();
    let linked = project_root(&temp.path().join("two")).await.unwrap();
    assert_eq!(linked, project_root(&repo.join("sub")).await.unwrap());
    assert_ne!(linked, project_root(temp.path()).await.unwrap());
}

#[tokio::test]
async fn memory_search_reaches_a_note_beyond_the_index_and_reads_share_one_budget() {
    let temp = tempfile::tempdir().unwrap();
    let store = MemoryTool::new(Arc::new(FileMemory::new(temp.path().to_path_buf(), QUOTA)));
    let cancel = CancellationToken::new();
    for i in 0..32 {
        let id = format!("runner-{i:02}");
        let input = MemoryInput {
            action: "save".into(),
            id: Some(id.clone()),
            title: Some(format!("Runner specification {i}")),
            text: Some(format!("Machine {id} has {}", "hardware ".repeat(64))),
            ..Default::default()
        };
        store.call(input, &cancel).await.unwrap();
    }
    let view = View::new(store, Some(2048), None);
    let empty = AiContext::default();
    let mut turns = vec![AiMessage::new(AiRole::User, "Look up the runner")];
    turns.extend(read_in_context("lookup", "runner-31", "cached"));
    let history = AiContext {
        messages: turns,
        ..AiContext::default()
    };
    let projected = view.prepare(&history).await;
    assert_eq!(projected.messages.len(), 3);
    assert!(
        projected.messages[0]
            .text()
            .starts_with("Look up the runner")
    );
    assert!(projected.messages[0].text().contains("runner-00"));
    assert_eq!(projected.messages[2].role, AiRole::Tool);
    let indexed = view.prepare(&empty).await;
    assert!(indexed.messages[0].text().contains("runner-00"));
    assert!(!indexed.messages[0].text().contains("runner-31"));
    assert!(estimate_context_tokens(&indexed) <= 64);
    let search = view
        .tool(None)
        .handler(
            "memory".into(),
            json!({"action":"search","query":"runner-31"})
                .as_object()
                .unwrap()
                .clone(),
        )
        .await
        .unwrap();
    assert!(matches!(search,roomkit_ai::ToolResult::Text(ref s) if s.contains("runner-31")));
    let read = view
        .tool(None)
        .handler(
            "memory".into(),
            json!({"action":"read","id":"runner-31"})
                .as_object()
                .unwrap()
                .clone(),
        )
        .await
        .unwrap();
    let message = |value| {
        AiMessage::new(
            AiRole::Tool,
            AiMessageContent::Parts(vec![AiContentPart::ToolResult(AiToolResultPart::new(
                "call", "memory", value,
            ))]),
        )
    };
    let input = AiContext {
        messages: vec![message(search), message(read.clone()), message(read)],
        ..Default::default()
    };
    let baseline = AiContext {
        messages: vec![message("…".into()); 3],
        ..Default::default()
    };
    let prepared = view.prepare(&input).await;
    assert!(estimate_context_tokens(&prepared) <= estimate_context_tokens(&baseline) + 64);
    assert!(
        prepared
            .messages
            .last()
            .unwrap()
            .text()
            .contains("Machine runner-31")
    );
    let full = AiContext {
        max_tokens: Some(2048),
        ..input
    };
    assert_eq!(
        estimate_context_tokens(view.prepare(&full).await.as_ref()),
        estimate_context_tokens(&baseline)
    );
}

/// A note longer than a read shows says how much of it is left out, where
/// an agent saving back what it read would cut the note; a short one reads
/// whole.
#[tokio::test]
async fn a_note_read_in_part_says_what_it_leaves_out() {
    let temp = tempfile::tempdir().unwrap();
    let store = MemoryTool::new(Arc::new(FileMemory::new(temp.path().to_path_buf(), QUOTA)));
    let cancel = CancellationToken::new();
    for (id, text) in [
        ("long", "word".repeat(2000)),
        ("short", "A few words.".into()),
    ] {
        let input = MemoryInput {
            action: "save".into(),
            id: Some(id.into()),
            title: Some(format!("A {id} note")),
            text: Some(text),
            ..Default::default()
        };
        store.call(input, &cancel).await.unwrap();
    }
    let view = View::new(store, Some(8192), None);
    let read = |id: &'static str| {
        let arguments = json!({"action":"read","id":id});
        let call = view
            .tool(None)
            .handler("memory".into(), arguments.as_object().unwrap().clone());
        async move {
            // Anything but text reads as nothing, which the checks refuse.
            match call.await.unwrap() {
                roomkit_ai::ToolResult::Text(text) => text,
                _ => String::new(),
            }
        }
    };
    let long = read("long").await;
    // 8,192 tokens of window allow a read 256 tokens: 1,023 characters.
    assert_eq!(long.chars().count(), 1023, "{long}");
    let (shown, notice) = long.split_once('…').unwrap();
    // What a read shows of a note: a line naming it, then its text.
    let named = shown.lines().next().unwrap().chars().count() + 1;
    let left_out = named + 8000 - shown.chars().count();
    assert!(
        notice.contains(&format!("{left_out} more characters are not shown")),
        "{notice}"
    );
    let short = read("short").await;
    assert!(short.ends_with("A few words."), "{short}");
}

/// A read of note `id` as a request holds it: the agent's call, then the
/// result it was given.
fn read_in_context(call: &str, id: &str, result: &str) -> [AiMessage; 2] {
    let arguments = json!({"action":"read","id":id});
    let asked = roomkit_ai::AiToolCallPart {
        arguments: arguments.as_object().unwrap().clone(),
        ..roomkit_ai::AiToolCallPart::new(call, "memory")
    };
    let answered = AiToolResultPart::new(call, "memory", result.to_owned());
    let parts = |part| AiMessageContent::Parts(vec![part]);
    [
        AiMessage::new(AiRole::Assistant, parts(AiContentPart::ToolCall(asked))),
        AiMessage::new(AiRole::Tool, parts(AiContentPart::ToolResult(answered))),
    ]
}

/// What `context` holds of the result of the call `call`.
fn result_in(context: &AiContext, call: &str) -> String {
    let parts = context.messages.iter().filter_map(|m| match &m.content {
        AiMessageContent::Parts(parts) => Some(parts),
        _ => None,
    });
    let found = parts.flatten().find_map(|part| match part {
        AiContentPart::ToolResult(result) if result.tool_call_id == call => Some(result.as_text()),
        _ => None,
    });
    found.unwrap()
}

/// A later request fits the memory results again in one allowance, the
/// latest first. A note cut there, for the first time or once more, still
/// ends by saying how much of the note is left out.
#[tokio::test]
async fn a_note_fitted_again_still_says_what_it_leaves_out() {
    let temp = tempfile::tempdir().unwrap();
    let store = MemoryTool::new(Arc::new(FileMemory::new(temp.path().to_path_buf(), QUOTA)));
    let view = View::new(store, Some(8192), None);
    let left_out = |text: &str| -> (usize, usize) {
        let (shown, counted) = text.rsplit_once("…\n[This note is cut here: ").unwrap();
        let count = counted.split(' ').next().unwrap().parse().unwrap();
        (shown.chars().count(), count)
    };
    // A note of 900 characters read whole, then one of 400: 607 characters
    // are left for the first.
    let whole = format!("first [1] A note\n{}", "a".repeat(900));
    let later = format!("second [1] Another\n{}", "b".repeat(400));
    let mut messages = read_in_context("one", "first", &whole).to_vec();
    messages.extend(read_in_context("two", "second", &later));
    let context = AiContext {
        messages,
        ..Default::default()
    };
    let prepared = view.prepare(&context).await;
    assert_eq!(result_in(&prepared, "two"), later);
    let (shown, count) = left_out(&result_in(&prepared, "one"));
    assert_eq!(shown + count, whole.chars().count());
    // An excerpt cut once more counts what both cuts leave out.
    let excerpt = result_in(&prepared, "one");
    let mut messages = read_in_context("one", "first", &excerpt).to_vec();
    messages.extend(read_in_context("two", "second", &"b".repeat(700)));
    let context = AiContext {
        messages,
        ..Default::default()
    };
    let again = view.prepare(&context).await;
    let (shown, count) = left_out(&result_in(&again, "one"));
    assert!(shown < 607, "{shown}");
    assert_eq!(shown + count, whole.chars().count());
}

#[tokio::test]
async fn only_registered_checkouts_share_the_primary_memory_scope() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().resolved().unwrap();
    git(&home, &["init", "-q"]);
    let child = home.join("independent");
    std::fs::create_dir(&child).unwrap();
    assert_eq!(repository_scope(&child, Some(&home)), None);
    let marker = child.join(".git");
    std::fs::write(
        &marker,
        format!("gitdir: {}\n", home.join(".git").display()),
    )
    .unwrap();
    assert_eq!(project_root(&child).await.unwrap(), child);
    std::fs::remove_file(&marker).unwrap();
    git(&child, &["init", "-q"]);
    std::fs::write(
        marker.join("commondir"),
        home.join(".git").as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    assert_ne!(project_root(&child).await.unwrap(), home.join(".git"));
}

#[test]
fn a_forged_omission_count_is_bounded_during_projection() {
    let text = format!(
        "{}…\n[This note is cut here: {} more characters are not shown. Saving this text back would lose them.]",
        "a".repeat(500),
        usize::MAX
    );
    let shown = super::view::note_excerpt(&text, 64);
    assert!(shown.contains("more characters are not shown"));
    assert!(shown.chars().count() < 256);
}
