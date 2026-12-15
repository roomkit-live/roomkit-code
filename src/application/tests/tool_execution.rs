//! Tool results, catalogue changes on resume and access boundaries.
use super::*;

#[tokio::test]
async fn real_tools_stream_results_and_resume_without_reexecution() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(
        root.path().join("src/lib.rs"),
        "pub fn forty_two() -> u8 { 42 }\n",
    )
    .unwrap();
    let mock = Mock::start(vec![
        ("list", json!({"path":"."})),
        ("glob", json!({"pattern":"**/*.rs"})),
        ("grep", json!({"pattern":"forty_two"})),
        ("read", json!({"path":"src/lib.rs"})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let session = turn(&app).await.snapshot().cloned().unwrap();
    assert_eq!(
        session
            .items
            .iter()
            .filter(
                |item| matches!(item, Item::Tool { call, .. } if call.state == ToolState::Succeeded)
            )
            .count(),
        4
    );
    let final_id = session
        .items
        .iter()
        .find_map(|item| match item {
            Item::Message(message) if message.text == "Project inspection complete." => {
                Some(message.id.clone())
            }
            _ => None,
        })
        .unwrap();
    assert!(session.can_interrupt);
    assert!(
        session
            .commands
            .iter()
            .any(|command| command.name == "effort")
    );
    assert!(
        session
            .commands
            .iter()
            .any(|command| command.name == "diagnostics")
    );
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let restored = app.session().snapshot().await.unwrap();
    assert!(
        restored
            .items
            .iter()
            .any(|item| matches!(item, Item::Message(message) if message.id == final_id))
    );
    assert_eq!(
        restored
            .items
            .iter()
            .filter(|item| matches!(item, Item::Tool { .. }))
            .count(),
        4
    );
    app.close().await.unwrap();
    let requests = mock.requests.lock().unwrap();
    assert_eq!(
        requests.len(),
        5,
        "Restoration must not reexecute tools or call the model"
    );
    let names: BTreeSet<_> = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    // The mode tools come with the plan tools.
    assert_eq!(
        names,
        interactive_tools()
            .into_iter()
            .chain(ENGINE_TOOLS)
            .collect()
    );
    assert!(
        requests[4]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "tool"
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains("pub fn forty_two()")))
    );
}

#[tokio::test]
async fn resumed_history_cannot_replace_the_current_wire_inventory_or_host_catalogue() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let stale = "I only have read-only tools. Shell is unavailable and all attempts failed.";
    let old = Mock::with_answer(vec![], stale).await;
    let settings = settings(project.path(), state.path(), &old.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn(&app).await;
    app.close().await.unwrap();
    drop(app);

    let current = Mock::start(vec![]).await;
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    let provider_id = saved_provider_id(&settings);
    edit_profile(
        &mut app,
        "providers",
        &format!("edit:{provider_id}"),
        &[("url", current.base_url.as_str())],
    )
    .await;
    turn_operation(&app, "check-current-capabilities").await;
    let wire = current.requests.lock().unwrap()[0].clone();
    let inventory = app.profiles.tools(app.view.agent.as_str()).await;
    let expected: BTreeSet<_> = inventory.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(expected, interactive_tools());
    let declared: BTreeSet<_> = wire["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    let engine: BTreeSet<_> = ENGINE_TOOLS.into_iter().collect();
    assert_eq!(declared, &expected | &engine);
    let messages = wire["messages"].as_array().unwrap();
    assert_eq!(messages[0]["role"], "system");
    let prompt = messages[0]["content"].as_str().unwrap();
    assert!(prompt.contains("Earlier assistant statements"));
    // The definitions name the tools: the prompt does not list them again.
    assert!(!prompt.contains("Current capability inventory"));
    assert!(
        messages.iter().any(|message| message["role"] == "assistant"
            && message["content"]
                .as_str()
                .is_some_and(|text| text.contains(stale))),
        "Preserve the user's history while supplying current capabilities separately"
    );

    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: settings.workspace.clone(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let task = tokio::spawn(app.session().run_with_commands(host, handler));
    assert!(matches!(event(&client).await, Event::Snapshot(_)));
    let Event::Choices { choices, .. } = command_event(&client, "main", "tools", "", 20).await
    else {
        panic!("Expected tool catalogue");
    };
    assert_eq!(
        choices
            .iter()
            .map(|choice| choice.value.as_str())
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert!(choices.iter().all(|choice| !choice.description.is_empty()));
    assert!(
        matches!(command_event(&client, "main", "tools", "shell", 21).await, Event::Notice { text, .. } if text.contains("no tool executed"))
    );
    assert_eq!(
        current.requests.lock().unwrap().len(),
        1,
        "/tools never asks the model or executes a tool"
    );
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn unregistered_tools_and_outside_reads_have_no_effect_or_disclosure() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("project");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(fixture.path().join("outside"), "outside-private-fixture").unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        (
            "unregistered_tool",
            json!({"path":"marker", "content":"unexpected"}),
        ),
        ("read", json!({"path":"../outside"})),
    ])
    .await;
    let app = Application::open(
        &settings(&root, state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let session = turn(&app).await.snapshot().cloned().unwrap();
    assert!(!root.join("marker").exists());
    assert!(session.items.iter().all(
        |item| !matches!(item, Item::Tool { call, .. } if call.state == ToolState::Succeeded)
    ));
    app.close().await.unwrap();
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(
        !serde_json::to_string(&*requests)
            .unwrap()
            .contains("outside-private-fixture")
    );
}
