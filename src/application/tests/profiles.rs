//! Profile forms, provider selection and persisted reasoning effort.
use super::*;

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn profiles_select_independent_providers_tools_and_auth_in_one_durable_conversation() {
    use roomkit_tui_engine::CommandResult;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let first = Mock::with_answer(vec![], "First agent answer").await;
    let second = Mock::with_answer(vec![], "Second agent answer").await;
    let mut settings = settings(root.path(), state.path(), &first.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    let room = app.view.room.clone();
    turn_operation(&app, "first-agent-turn").await;
    add_connection(
        &app,
        &[
            ("id", "secondary"),
            ("label", "Second connection"),
            ("url", &second.base_url),
            ("auth", "stored"),
            ("key", "fixture-private-key"),
        ],
    )
    .await;
    edit_profile(
        &mut app,
        "agents",
        "add",
        &[
            ("id", "reviewer"),
            ("label", "Reviewer"),
            ("provider", "secondary"),
            ("model", "second-model"),
            ("context", "32768"),
            (
                "instructions",
                "Review carefully with this distinct instruction.",
            ),
            ("tools", "read, code_outline"),
        ],
    )
    .await;
    assert_eq!(app.view.room, room);
    assert_eq!(app.view.agent.as_str(), "reviewer");
    let second_session = turn_operation(&app, "second-agent-turn").await;
    assert_eq!(first.requests.lock().unwrap().len(), 1);
    let request = second.requests.lock().unwrap()[0].clone();
    assert_eq!(
        second.headers.lock().unwrap().as_slice(),
        ["Bearer fixture-private-key"]
    );
    assert_eq!(request["model"], "second-model");
    assert!(
        request["messages"]
            .to_string()
            .contains("First agent answer")
    );
    assert!(
        request["messages"]
            .to_string()
            .contains("distinct instruction")
    );
    assert!(!request.to_string().contains("fixture-private-key"));
    let tools: BTreeSet<_> = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        BTreeSet::from(["read", "code_outline", "send_message"])
            .into_iter()
            .chain(ENGINE_TOOLS)
            .collect()
    );
    let snapshot = second_session.snapshot().cloned().unwrap();
    assert!(
        snapshot
            .actors
            .iter()
            .any(|a| a.id.as_str() == "reviewer" && a.name == "Reviewer")
    );
    for (author, answer) in [
        ("code", "First agent answer"),
        ("reviewer", "Second agent answer"),
    ] {
        assert!(snapshot.items.iter().any(
            |item| matches!(item, Item::Message(m) if m.actor.as_str() == author && m.text == answer)
        ));
    }
    assert!(!format!("{snapshot:?}").contains("fixture-private-key"));
    let CommandResult::Switch(view) = profile_command(
        &app,
        Command::Invoke {
            name: "agents".into(),
            arguments: "select:code".into(),
        },
    )
    .await
    .unwrap() else {
        panic!("Expected switch")
    };
    app.view = *view;
    turn_operation(&app, "back-to-first-agent").await;
    assert_eq!(first.requests.lock().unwrap().len(), 2);
    assert_eq!(second.requests.lock().unwrap().len(), 1);
    assert!(first.headers.lock().unwrap().iter().all(String::is_empty));
    let CommandResult::Switch(view) = profile_command(
        &app,
        Command::Invoke {
            name: "agents".into(),
            arguments: "select:reviewer".into(),
        },
    )
    .await
    .unwrap() else {
        panic!("Expected switch")
    };
    app.view = *view;
    // Editing a stored-key connection without entering a key retains it.
    edit_profile(
        &mut app,
        "providers",
        "edit:secondary",
        &[("label", "Renamed connection")],
    )
    .await;
    app.close().await.unwrap();
    drop(app);
    settings.base_url.clear();
    settings.model.clear();
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(app.view.agent.as_str(), "reviewer");
    assert_eq!(app.view.context_capacity, Some(32768));
    let snapshot = app.session().snapshot().await.unwrap();
    assert!(snapshot.items.len() >= 6);
    assert!(!format!("{snapshot:?}").contains("fixture-private-key"));
    turn_operation(&app, "after-restart").await;
    assert_eq!(
        second.headers.lock().unwrap().last().unwrap(),
        "Bearer fixture-private-key"
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn unconfigured_start_can_create_profiles_without_a_dummy_model_or_endpoint() {
    use roomkit_tui_engine::CommandResult;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let provider = Mock::start(vec![]).await;
    let mut settings = settings(root.path(), state.path(), &provider.base_url);
    settings.base_url.clear();
    settings.model.clear();
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(app.view.model.is_none());
    assert!(app.view.submission_error.is_some());
    let setup = || Command::Invoke {
        name: "setup".into(),
        arguments: String::new(),
    };
    let snap = app.session().snapshot().await.unwrap();
    assert_eq!(snap.setup_action().unwrap().0.name, "setup");
    let first = profile_command(&app, setup()).await.unwrap();
    assert!(
        matches!(first, CommandResult::Events(events) if matches!(&events[..], [Event::Choices { command, .. }] if command == "providers"))
    );
    add_connection(&app, &[("id", "local"), ("url", &provider.base_url)]).await;
    settings.session = Some(app.view.room.to_string());
    app.close().await.unwrap();
    drop(app);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    assert!(
        app.view
            .submission_error
            .as_deref()
            .unwrap()
            .contains("/setup")
    );
    let CommandResult::Events(events) = profile_command(&app, setup()).await.unwrap() else {
        panic!("Expected catalogue")
    };
    assert!(
        matches!(&events[0], Event::Choices { choices, .. } if choices[0].value == "model:local:discovered-model")
    );
    edit_profile(
        &mut app,
        "providers",
        "model:local:discovered-model",
        &[("id", "assistant"), ("tools", "")],
    )
    .await;
    assert!(app.view.submission_error.is_none());
    assert!(
        app.session()
            .snapshot()
            .await
            .unwrap()
            .setup_action()
            .is_none()
    );
    assert_eq!(app.view.model.as_ref().unwrap().model, "discovered-model");
    turn_operation(&app, "first-configured-turn").await;
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
    app.close().await.unwrap();
}

#[tokio::test]
async fn stale_or_conflicting_forms_cannot_replace_a_working_agent() {
    use roomkit_tui::protocol::FormValues;
    use roomkit_tui_engine::CommandResult;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let provider = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &provider.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let open = || Command::Invoke {
        name: "agents".into(),
        arguments: "edit:code".into(),
    };
    let first = profile_command(&app, open()).await.unwrap();
    let second = profile_command(&app, open()).await.unwrap();
    let extract = |result| {
        let CommandResult::Events(events) = result else {
            panic!("Expected form")
        };
        events
            .into_iter()
            .find_map(|event| match event {
                Event::Form { form, .. } => Some(form),
                _ => None,
            })
            .unwrap()
    };
    let old = extract(first);
    let form = extract(second);
    assert_ne!(old.id, form.id);
    let mut values = form
        .fields
        .iter()
        .map(|f| (f.name.clone(), f.value.clone()))
        .collect::<FormValues>();
    assert!(
        profile_command(
            &app,
            Command::SubmitForm {
                name: "agents".into(),
                form: old.id,
                values: Box::new(values.clone())
            }
        )
        .await
        .is_err()
    );
    values.insert("model", "should-not-be-used");
    let submit = Command::SubmitForm {
        name: "agents".into(),
        form: form.id.clone(),
        values: Box::new(values),
    };
    let mut wrong_view = app.view.clone();
    wrong_view.room = roomkit::model::RoomId::new("other-room").unwrap();
    assert!(
        app.profiles
            .handle(
                &app.kit,
                app.channel.id(),
                Request::new(
                    RequestId::new(1),
                    "other-view",
                    "other-room",
                    submit.clone()
                ),
                wrong_view
            )
            .await
            .is_err()
    );
    // Simulate an external editor changing the saved project while this form is open.
    let projects = std::fs::read_dir(state.path().join("projects")).unwrap();
    let file = projects
        .into_iter()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("agents.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["agents"]["code"]["label"] = "External edit".into();
    std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let error = profile_command(&app, submit).await.unwrap_err().to_string();
    assert!(error.contains("changed in another instance"));
    turn_operation(&app, "after-rejected-edit").await;
    assert_eq!(
        provider.requests.lock().unwrap()[0]["model"],
        "fixture-model"
    );
    // Reopening adopts the new disk revision and issues a fresh token.
    let reopened = extract(profile_command(&app, open()).await.unwrap());
    assert_eq!(
        reopened
            .fields
            .iter()
            .find(|f| f.name == "label")
            .unwrap()
            .value,
        "External edit"
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn effort_selection_persists_reconfigures_requests_and_can_restore_provider_default() {
    use roomkit_tui_engine::CommandResult;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    let room = app.view.room.clone();
    for effort in ["high", "default"] {
        let CommandResult::Switch(view) = profile_command(
            &app,
            Command::Invoke {
                name: "effort".into(),
                arguments: effort.into(),
            },
        )
        .await
        .unwrap() else {
            panic!("Expected refreshed view")
        };
        app.view = *view;
        assert_eq!(app.view.room, room);
        assert_eq!(
            app.view.model.as_ref().unwrap().effort.as_deref(),
            Some(effort)
        );
        turn_operation(&app, effort).await;
        let request = mock.requests.lock().unwrap().last().unwrap().clone();
        if effort == "default" {
            assert!(request.get("reasoning_effort").is_none());
        } else {
            assert_eq!(request["reasoning_effort"], effort);
        }
    }
    // The agent form uses the same persisted setting as the quick command.
    edit_profile(&mut app, "agents", "edit:code", &[("effort", "medium")]).await;
    assert!(
        profile_command(
            &app,
            Command::Invoke {
                name: "effort".into(),
                arguments: "unsupported".into()
            }
        )
        .await
        .is_err()
    );
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(
        app.view.model.as_ref().unwrap().effort.as_deref(),
        Some("medium")
    );
    turn_operation(&app, "after-restart").await;
    assert_eq!(
        mock.requests.lock().unwrap().last().unwrap()["reasoning_effort"],
        "medium"
    );
    app.close().await.unwrap();
}
