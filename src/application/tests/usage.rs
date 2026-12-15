//! Context accounting and consumption across tool rounds.
use super::*;

#[tokio::test]
async fn outline_and_targeted_read_report_context_separately_from_consumption() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let source =
        "pub fn first() -> u8 { 1 }\npub fn second() -> u8 { 2 }\npub fn third() -> u8 { 3 }\n";
    std::fs::write(project.path().join("sample.rs"), source).unwrap();
    let mock = Mock::with_reports(vec![
        ("code_outline", json!({"path":"sample.rs"})),
        ("read", json!({"path":"sample.rs", "offset":2, "limit":1})),
    ], "The second function returns 2.", vec![
        Some(json!({"prompt_tokens":200,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":100}})),
        Some(json!({"prompt_tokens":300,"completion_tokens":30,"prompt_tokens_details":{"cached_tokens":200}})),
        Some(json!({"prompt_tokens":400,"completion_tokens":40,"prompt_tokens_details":{"cached_tokens":300}})),
    ]).await;
    let mut settings = settings(project.path(), state.path(), &mock.base_url);
    settings.context_window = Some(1024);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let session = turn(&app).await;
    assert_eq!(session.context().unwrap().tokens, 440);
    assert_eq!(session.context().unwrap().capacity, Some(1024));
    let usage = session.usage().unwrap();
    assert_eq!(
        (
            usage.input_tokens,
            usage.output_tokens,
            usage.cached_input_tokens
        ),
        (Some(900), Some(90), 600)
    );
    assert!(usage.complete);
    let screen = roomkit_tui::render::screen(
        &session,
        240,
        45,
        &crate::tool_views::renderers(project.path()),
    );
    let text = screen.lines.join("\n");
    assert!(text.contains("3 symbols") && text.contains("pub fn first()"));
    assert!(!text.contains("\"symbols\""));
    assert!(text.contains("context 440/1024"));
    assert_eq!(
        std::fs::read_to_string(project.path().join("sample.rs")).unwrap(),
        source
    );
    let requests = mock.requests.lock().unwrap().clone();
    let result = requests[2]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "tool")
        .unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(result.contains("pub fn second()"));
    assert!(!result.contains("pub fn first()") && !result.contains("pub fn third()"));
    app.close().await.unwrap();
    drop(app);
    let resumed = Application::open(&settings, String::new()).await.unwrap();
    let restored = resumed.session().snapshot().await.unwrap();
    assert_eq!(restored.context.as_ref(), session.context());
    assert_eq!(restored.usage.as_ref(), session.usage());
    assert_eq!(mock.requests.lock().unwrap().len(), 3);
    resumed.kit.close().await.unwrap();
}

#[tokio::test]
async fn missing_last_usage_is_unknown_and_previous_round_totals_are_partial() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::with_reports(
        vec![("list", json!({"path":"."}))],
        "Done.",
        vec![
            Some(json!({"prompt_tokens":100,"completion_tokens":10})),
            None,
        ],
    )
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let session = turn(&app).await;
    assert!(session.context().is_none());
    let usage = session.usage().cloned().unwrap();
    assert_eq!(usage.input_tokens, Some(100));
    assert!(!usage.complete);
    app.close().await.unwrap();
}
