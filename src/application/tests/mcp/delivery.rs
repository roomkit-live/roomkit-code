//! Exercise the transport through the application's real tool loop.
use super::*;

#[tokio::test]
async fn long_text_keeps_the_tail_in_the_room_and_schema_violations_never_become_answers() {
    for mode in ["long-result", "required-output"] {
        let root = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let mut calls = vec![("mcp__demo__read", json!({}))];
        if mode == "long-result" {
            calls.push((
                "read_stored_result",
                json!({"result_id":"evicted_call-0","offset":1499,"limit":64}),
            ));
        }
        let mock = Mock::start(calls).await;
        let settings = settings(root.path(), state.path(), &mock.base_url);
        let app = Application::open(&settings, String::new()).await.unwrap();
        configure(&app, root.path(), "demo", mode, "5").await;
        app.policy.set("main", "yolo").unwrap();
        turn(&app).await;
        app.close().await.unwrap();
        let requests = mock.requests.lock().unwrap();
        let messages = &requests[1]["messages"];
        if mode == "long-result" {
            assert!(messages.to_string().contains("evicted_call-0"));
            let reply = requests[2]["messages"].as_array().unwrap().last().unwrap();
            let page: Value = serde_json::from_str(reply["content"].as_str().unwrap()).unwrap();
            assert_eq!(page["total_lines"], 1501, "{page}");
            assert!(
                page["content"]
                    .as_str()
                    .unwrap()
                    .ends_with("END_OF_FIXTURE")
            );
        } else {
            let reply = messages.as_array().unwrap().last().unwrap()["content"].to_string();
            assert!(!reply.contains("Fixture MCP result"), "{reply}");
            assert!(reply.contains("failed (RuntimeError)"), "{reply}");
            assert_eq!(
                std::fs::read_to_string(root.path().join("demo.trace")).unwrap(),
                "read\n"
            );
        }
    }
}

#[tokio::test]
async fn cancelling_http_notifies_the_right_request_and_allows_immediate_reuse() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let fixture = HttpFixture::start(root.path()).await;
    let mock = Mock::start(vec![
        ("mcp__remote__read", json!({"wait":true})),
        ("mcp__remote__read", json!({})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure_http(&app, root.path(), "add-http", &fixture.url).await;
    app.policy.set("main", "yolo").unwrap();
    let (client, task) = attach(&app, root.path()).await;
    let submit = || Command::Submit {
        agent: app.view.agent.as_str().into(),
        text: "Call the HTTP fixture".into(),
    };
    command(&client, 92, "main", submit());
    let run = loop {
        if let Event::RunStarted { run, .. } = event(&client).await {
            break run;
        }
    };
    let trace = root.path().join("http.trace");
    let wait_for = |needle: &'static str| {
        let path = trace.clone();
        tokio::time::timeout(Duration::from_secs(5), async move {
            while !std::fs::read_to_string(&path)
                .unwrap_or_default()
                .contains(needle)
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    wait_for("waiting").await.unwrap();
    command(&client, 93, "main", Command::Interrupt { run });
    assert_eq!(finish(&client, 92).await.0, RunOutcome::Interrupted);
    command(&client, 94, "main", submit());
    assert_eq!(finish(&client, 94).await.0, RunOutcome::Completed);
    wait_for("cancelled").await.unwrap();
    assert!(
        mock.requests.lock().unwrap()[2]["messages"]
            .to_string()
            .contains("HTTP fixture read")
    );
    assert_eq!(
        std::fs::read_to_string(&trace)
            .unwrap()
            .matches("cancelled")
            .count(),
        1
    );
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}
