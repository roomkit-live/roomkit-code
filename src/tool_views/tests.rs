use super::*;
use serde_json::json;

fn call(name: &str, data: serde_json::Value) -> ToolCall {
    ToolCall::new(
        "call",
        name,
        json!({"pattern":"answer"}),
        ToolState::Succeeded,
    )
    .with_text(json!({"data":data,"text":"model rendering"}).to_string())
    .with_duration_ms(1)
}

fn plain(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn empty_or_fully_visible_results_have_no_additional_details() {
    let files = Files::default();
    for (name, data) in [
        (
            "glob",
            json!({"path":".","entries":[],"truncated":false,"next_offset":null,"skipped_entries":0}),
        ),
        (
            "list",
            json!({"path":".","entries":[{"name":"a","path":"a","kind":"file"}],"truncated":true,"next_offset":1,"skipped_entries":0}),
        ),
        (
            "read",
            json!({"path":"empty.txt","lines":[],"truncated":false,"next_offset":null,"revision":"fixture"}),
        ),
        (
            "read",
            json!({"path":"short.txt","lines":[{"number":1,"text":"small"}],"truncated":false,"next_offset":null,"revision":"fixture"}),
        ),
        (
            "grep",
            json!({"path":".","matches":[],"truncated":false,"next_offset":null,"skipped_files":0,"skipped_entries":0,"skipped_lines":0}),
        ),
    ] {
        let call = call(name, data);
        assert!(
            !files.has_expanded_details(&call),
            "{name} has nothing more to show"
        );
        assert_eq!(
            files.render_styled(&call, false),
            files.render_styled(&call, true)
        );
    }
    let found = call(
        "grep",
        json!({"path":".","matches":[{"path":"file","line":2,"text":"match","context_before":[{"number":1,"text":"context"}]}],"truncated":false,"next_offset":null,"skipped_files":0,"skipped_entries":0,"skipped_lines":0}),
    );
    assert!(files.has_expanded_details(&found));
}

#[test]
fn directory_presentations_are_compact_and_expansion_shows_the_full_page() {
    let call = call(
        "list",
        json!({"path":".","entries":[
        {"name":"src","path":"src","kind":"directory"},
        {"name":"Cargo.toml","path":"Cargo.toml","kind":"file"},
        {"name":"README.md","path":"README.md","kind":"file"}
    ],"truncated":true,"next_offset":4,"skipped_entries":0}),
    );
    let source = call.text.clone();
    assert!(Files::default().has_expanded_details(&call));
    let short = Files::default().render_styled(&call, false);
    assert!(plain(&short).contains("3 entries") && plain(&short).contains("▸ src/"));
    assert!(!plain(&short).contains("README.md"));
    assert!(plain(&Files::default().render_styled(&call, true)).contains("README.md"));
    assert!(plain(&short).contains("next offset 4"));
    assert_eq!(call.text, source);
    assert!(
        call.data.is_none(),
        "Display parsing must not promote text into protocol data"
    );
}

#[test]
fn source_and_search_views_show_paths_line_numbers_and_semantic_colors() {
    let read = call(
        "read",
        json!({"path":"src/lib.rs","lines":[{"number":7,"text":"pub fn answer() -> u8 { 42 }"}],"truncated":false,"next_offset":null,"revision":"fixture"}),
    );
    let rendered = Files::default().render_styled(&read, true);
    assert!(plain(&rendered).contains("src/lib.rs · lines 7–7"));
    assert!(plain(&rendered).contains("   7 │ pub fn answer()"));
    assert!(
        rendered
            .iter()
            .flatten()
            .any(|span| span.tone == Tone::Keyword)
    );
    assert!(
        rendered
            .iter()
            .flatten()
            .any(|span| span.tone == Tone::Number)
    );
    let grep = call(
        "grep",
        json!({"path":".","matches":[{"path":"src/lib.rs","line":7,"text":"pub fn answer() -> u8 { 42 }","context_before":[{"number":6,"text":"// explanation"}]},{"path":"src/big.rs","line":1,"text":format!("const DATA: &str = \"{}", "x".repeat(50_000)),"clipped":true}],"truncated":false,"next_offset":null,"skipped_files":1,"skipped_entries":2,"skipped_lines":3}),
    );
    let rendered = Files::default().render_styled(&grep, true);
    assert!(plain(&rendered).contains("src/lib.rs:7") && plain(&rendered).contains("src/lib.rs:6"));
    assert!(plain(&rendered).contains("1 binary or non-UTF-8 file skipped"));
    // A scan that left names or long lines out says so, as for files.
    assert!(plain(&rendered).contains("2 non-UTF-8 names skipped"));
    assert!(plain(&rendered).contains("3 lines too long to search skipped"));
    // The clipped mark leads its row: the card cuts a 50 KB match's end.
    let clipped = rendered.iter().any(|line| {
        line.first()
            .is_some_and(|span| span.text.starts_with("src/big.rs:1"))
            && line
                .get(1)
                .is_some_and(|span| span.text.contains("clipped"))
    });
    assert!(clipped, "{}", plain(&rendered));
    // A collapsed card, which shows two matches, still says what was left out.
    assert!(plain(&Files::default().render_styled(&grep, false)).contains("· 6 skipped"));
    let listed = call(
        "list",
        json!({"path":".","entries":[{"name":"a","path":"a","kind":"file"}],"truncated":false,"next_offset":null,"skipped_entries":4}),
    );
    let listed = plain(&Files::default().render_styled(&listed, false));
    assert!(listed.contains("4 non-UTF-8 names skipped") && listed.contains("· 4 skipped"));
}

#[test]
fn refusals_and_unrecognized_payloads_keep_their_actual_output() {
    let mut call = call("list", json!({"unexpected":"payload"}));
    assert!(plain(&Files::default().render_styled(&call, true)).contains("payload"));
    call.state = ToolState::Denied;
    call.text = "Reading is disabled".into();
    assert!(plain(&Files::default().render_styled(&call, false)).contains("Reading is disabled"));
    assert!(!plain(&Files::default().render_styled(&call, false)).contains("entries"));
    assert_eq!(call.state, ToolState::Denied);
}

#[test]
fn process_status_shows_each_listed_process() {
    let status = call(
        "process_status",
        json!({"processes":[{
            "process_id":"p1","cwd":".","state":"running","end":null,
            "exit_code":null,"signal":null,"timeout_ms":300000,
            "output_complete":false,"stdin_closed":false,
            "stdout_bytes":0,"stderr_bytes":0,
            "stdout_retained_from":0,"stderr_retained_from":0,"error":null
        }]}),
    );
    let shown = plain(&processes::Processes.render_styled(&status, false));
    assert!(
        shown.contains("1 retained processes") && shown.contains("p1 · running"),
        "{shown}"
    );
}

#[test]
fn shell_failures_and_partial_patches_remain_explicit_after_tool_completion() {
    let shell = call(
        "shell",
        json!({
            "cwd":".","exit_code":2,"signal":null,"timed_out":false,"timeout_ms":10000,
            "output_complete":true,
            "stdout":{"text":"","truncated":false,"omitted_bytes":0,"total_bytes":0},
            "stderr":{"text":"test failed","truncated":false,"omitted_bytes":0,"total_bytes":11}
        }),
    );
    let lines = changes::Changes.render_styled(&shell, false);
    assert!(plain(&lines).contains("cwd: ."));
    assert!(plain(&lines).contains("exit 2") && plain(&lines).contains("test failed"));
    assert!(
        lines
            .iter()
            .flatten()
            .any(|span| span.text == "exit 2" && span.tone == Tone::Warning)
    );
    // A command that runs on in the background has not failed.
    let background = call(
        "shell",
        json!({
            "cwd":".","exit_code":null,"signal":null,"timed_out":false,"timeout_ms":10000,
            "output_complete":false,"process_id":"p3",
            "stdout":{"text":"","truncated":false,"omitted_bytes":0,"total_bytes":0},
            "stderr":{"text":"","truncated":false,"omitted_bytes":0,"total_bytes":0}
        }),
    );
    let lines = changes::Changes.render_styled(&background, false);
    assert!(
        lines
            .iter()
            .flatten()
            .any(|span| span.text == "running in the background as p3" && span.tone == Tone::Muted),
        "{}",
        plain(&lines)
    );
    assert!(!plain(&lines).contains("exit unknown"));
    let preview = call(
        "patch",
        json!({"dry_run":true,"completed":true,"previews":[],"applied":[],"failure":null}),
    );
    assert!(
        plain(&changes::Changes.render_styled(&preview, false))
            .contains("Preview only · no files changed")
    );
    let partial = call(
        "patch",
        json!({"dry_run":false,"completed":false,"previews":[],"applied":[{"index":1,"operation":"add","path":"created.txt"}],"failure":{"index":2,"cancelled":false,"message":"Source changed"}}),
    );
    let lines = changes::Changes.render_styled(&partial, true);
    assert!(plain(&lines).contains("partially applied"));
    assert!(plain(&lines).contains("Committed: Add created.txt"));
    assert!(plain(&lines).contains("Source changed"));
}

#[test]
fn read_counts_rows_lost_to_the_highlighter_byte_limit() {
    let read = call(
        "read",
        json!({
            "path":"long.txt", "revision":"fixture", "truncated":false, "next_offset":null,
            "lines":[
                {"number":10,"text":"é".repeat(40_000)}, {"number":11,"text":"second"},
                {"number":12,"text":"third"}, {"number":13,"text":"fourth"}
            ]
        }),
    );
    assert!(!Files::default().has_expanded_details(&read));
    for expanded in [false, true] {
        let shown = plain(&Files::default().render_styled(&read, expanded));
        assert!(shown.contains("  10 │ ") && shown.contains("é…"));
        assert!(!shown.contains("  11 │ "));
        assert!(shown.contains("3 more lines in this result"));
    }
}

#[test]
fn process_details_show_the_actual_directory_and_literal_stdin() {
    let start = call(
        "process_start",
        json!({
            "process_id":"p2","cwd":"crates/fs","state":"running","timeout_ms":10,
            "output_complete":false,"stdin_closed":false,"stdout_bytes":0,"stderr_bytes":0,
            "stdout_retained_from":0,"stderr_retained_from":0
        }),
    );
    assert!(plain(&processes::Processes.render_styled(&start, false)).contains("cwd: crates/fs"));
    let mut write = call(
        "process_write",
        json!({
            "process_id":"p2","bytes_written":5,"complete":true,"stdin_closed":true
        }),
    );
    write.arguments = json!({"process_id":"p2", "text":"yes\n", "close_stdin":true});
    let shown = plain(&processes::Processes.render_styled(&write, false));
    assert!(shown.contains(r#"stdin: "yes\n""#) && shown.contains("stdin closed"));
    assert!(!processes::Processes.has_expanded_details(&write));
}

#[test]
fn patch_expansion_shares_a_diff_budget_and_bounds_minified_lines() {
    let added = json!({"kind":"added","new_line":1,"text":"é".repeat(2_000)});
    let preview = json!({
        "index":1,"operation":"add","path":"min.js","changed":true,"text":"",
        "diff":{"old_path":"", "new_path":"min.js","changed":true,"additions":2,
            "deletions":0,"context_lines":0,"hunks":[{
                "old_start":0,"old_count":0,"new_start":1,"new_count":2,"lines":[added,added]
            }]}
    });
    let patch = call(
        "patch",
        json!({"dry_run":true,"completed":true,"applied":[],
        "previews":vec![preview;101],"failure":null}),
    );
    assert!(changes::Changes.has_expanded_details(&patch));
    for (expanded, limit, left) in [(false, 2, 99), (true, 96, 5)] {
        let rows = changes::Changes.render_styled(&patch, expanded);
        let shown = plain(&rows);
        assert_eq!(shown.matches("+ é").count(), limit);
        assert!(shown.contains(&format!("{left} more file previews")));
        assert!(rows.iter().flatten().all(|span| span.text.len() <= 2_050));
        assert!(shown.contains('…'));
    }
}

#[test]
fn compact_views_offer_expansion_for_hidden_text_in_current_and_legacy_calls() {
    let renderers: [(&dyn ToolRenderer, &str, Value); 3] = [
        (
            &changes::Changes,
            "shell",
            json!({"cwd":".","exit_code":0,"timed_out":false,"timeout_ms":10,
                "output_complete":true,"stdout":{"text":"","total_bytes":0,"truncated":false,"omitted_bytes":0},
                "stderr":{"text":"1\n2\n3","total_bytes":5,"truncated":false,"omitted_bytes":0}}),
        ),
        (
            &processes::Processes,
            "output_read",
            json!({"offset":0,"next_offset":5,"has_more":false,"bytes":[49,10,50,10,51],"text":"1\n2\n3",
                "archive":{"archive_id":"a","stored_bytes":5,"observed_bytes":5,"eof":true,"finished":true,"complete":true}}),
        ),
        (
            &web::Web,
            "web_search",
            json!({"provider":"search", "query":"sample", "omitted_results":0,"payload":{"kind":"results","results":[{"url":"https://example.org/", "content":"excerpt"}]}}),
        ),
    ];
    for (renderer, name, data) in renderers {
        let legacy = call(name, data.clone());
        assert!(renderer.has_expanded_details(&legacy));
        let current = legacy.with_data(json!({"data":data}));
        assert!(renderer.has_expanded_details(&current));
        assert_ne!(
            renderer.render_styled(&current, false),
            renderer.render_styled(&current, true)
        );
        let mut empty = current.with_data(json!({"data":{}}));
        assert!(!renderer.has_expanded_details(&empty));
        empty.state = ToolState::Denied;
        assert!(!renderer.has_expanded_details(&empty));
    }
}

#[test]
fn a_large_pending_argument_has_a_bounded_literal_preview() {
    let write = ToolCall::new(
        "pending",
        "write",
        json!({"content":"é".repeat(50_000)}),
        ToolState::Running,
    );
    let shown = plain(&changes::Changes.render_styled(&write, false));
    assert!(shown.starts_with(r#"args: {"content":"é"#) && shown.ends_with('…'));
    assert!(shown.len() <= 8_192 + "args: ".len());
}

#[test]
fn test_runner_activity_preserves_argument_boundaries() {
    let call = ToolCall::new(
        "id",
        crate::names::RUN_TESTS,
        json!({"program": "cargo", "args": ["test", "two words", "", "--locked"]}),
        ToolState::Succeeded,
    );
    assert_eq!(
        labels::activity(&call).as_deref(),
        Some(r#"Run tests with cargo test "two words" "" --locked"#)
    );
}

#[test]
fn file_operations_show_confirmed_outcomes_and_escape_control_characters() {
    let renderer = changes::Changes;
    let transfer = json!({"source":"a\nb","destination":"dest","kind":"file",
        "files":1,"directories":0,"bytes":17,"created_directories":[]});
    let directory = json!({"path":"dir","created":false,"created_directories":[]});
    for (name, data, expected) in [
        ("copy", transfer.clone(), r"Copied a\nb → dest · 17 bytes"),
        ("move", transfer, r"Moved a\nb → dest"),
        (
            "make_directory",
            directory,
            "Directory already exists · dir",
        ),
        (
            "trash",
            json!({"path":"dir","kind":"directory"}),
            "Moved dir to the trash",
        ),
    ] {
        let mut action = call(name, data);
        assert_eq!(plain(&renderer.render_styled(&action, false)), expected);
        action.state = ToolState::Failed;
        assert_ne!(plain(&renderer.render_styled(&action, false)), expected);
    }
}
