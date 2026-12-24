//! Recovery from timeouts, refusals and transient provider failures.
use super::*;

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn provider_timeouts_and_refusals_have_actionable_private_diagnostics() {
    // A timeout and a rate limit are tried 3 more times before the turn fails
    // (RMK-1531); a refused credential is not.
    for (status, delay, expected, tries) in [
        (
            axum::http::StatusCode::OK,
            Duration::from_secs(3),
            "timed out",
            4,
        ),
        (
            axum::http::StatusCode::UNAUTHORIZED,
            Duration::ZERO,
            "access denied",
            1,
        ),
        (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            Duration::ZERO,
            "quota",
            4,
        ),
    ] {
        let project = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |_request: axum::body::Bytes| {
                let seen = seen.clone();
                async move {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    (
                        status,
                        Json(json!({"error":{"message":"secret-key and private server details"}})),
                    )
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut settings = settings(project.path(), state.path(), &base);
        settings.provider_timeout_seconds = 1;
        let app = Application::open(&settings, "secret-key".to_owned())
            .await
            .unwrap();
        let (client, host) = connection(NonZeroUsize::new(256).unwrap());
        let task = tokio::spawn(app.session().run(host));
        let Event::Snapshot(snapshot) = event(&client).await else {
            panic!("Expected snapshot")
        };
        command(
            &client,
            1,
            "main",
            Command::Submit {
                agent: "code".into(),
                text: "Inspect".into(),
            },
        );
        let mut session = Session::default();
        session.apply(Event::Snapshot(snapshot));
        loop {
            let next = event(&client).await;
            let done = matches!(
                next,
                Event::RunFinished {
                    outcome: RunOutcome::Failed,
                    ..
                }
            );
            session.apply(next);
            if done {
                break;
            }
        }
        let notice = session.error().unwrap();
        assert!(notice.contains(expected), "{notice}");
        // A refusal (4xx) shows the provider's words, never the API key,
        // which the adapter removes; a timeout shows none.
        assert!(!notice.contains("secret-key"), "{notice}");
        assert_eq!(
            notice.contains("\nProvider says: ") && notice.contains(" and private server details"),
            status.is_client_error(),
            "{notice}"
        );
        assert!(session.context().is_none());
        // ON_ERROR runs asynchronously; engine close drains its observers.
        drop(client);
        task.await.unwrap().unwrap();
        app.close().await.unwrap();
        let log =
            std::fs::read_to_string(app._storage.database.with_file_name("diagnostics.jsonl"))
                .unwrap();
        assert!(log.contains("engine_error"), "{log}");
        assert!(log.contains(expected), "{log}");
        assert!(!log.contains("secret-key") && !log.contains("private server details"));
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            tries,
            "{expected}: only a failure worth another try is tried again"
        );
        server.abort();
    }
}

/// RMK-1531: a server that fails once with a 503 answers the next try, and
/// the turn completes with that answer.
#[tokio::test]
async fn a_transient_provider_failure_is_tried_again_and_the_turn_completes() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |_request: axum::body::Bytes| {
            let seen = seen.clone();
            async move {
                if seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    let busy = json!({"error":{"message":"overloaded"}}).to_string();
                    return (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        [("content-type", "application/json")],
                        busy,
                    );
                }
                let delta =
                    json!({"choices":[{"index":0,"delta":{"content":"ANSWER_AFTER_RETRY"}}]});
                let done = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
                (
                    axum::http::StatusCode::OK,
                    [("content-type", "text/event-stream")],
                    format!("data: {delta}\n\ndata: {done}\n\ndata: [DONE]\n\n"),
                )
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let app = Application::open(
        &settings(project.path(), state.path(), &base),
        "key".to_owned(),
    )
    .await
    .unwrap();
    let session = turn(&app).await.snapshot().cloned().unwrap();
    app.close().await.unwrap();
    server.abort();

    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(
        session
            .items
            .iter()
            .any(|item| matches!(item, Item::Message(m) if m.text == "ANSWER_AFTER_RETRY")),
        "{:?}",
        session.items
    );
}
