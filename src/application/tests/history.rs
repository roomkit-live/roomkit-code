//! Durable session history, attachment ownership and automatic drafts.
use super::*;

#[tokio::test]
async fn histories_are_scoped_to_project_and_session_and_storage_has_one_owner() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let mut settings = settings(first.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn(&app).await;
    assert!(Application::open(&settings, String::new()).await.is_err());
    app.close().await.unwrap();
    drop(app);
    settings.session = Some("separate".into());
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(app.session().snapshot().await.unwrap().items.is_empty());
    app.close().await.unwrap();
    drop(app);
    settings.workspace = second.path().canonicalize().unwrap();
    settings.session = Some("main".into());
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(app.session().snapshot().await.unwrap().items.is_empty());
    use roomkit_tui_engine::{CommandHandler, CommandResult};
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: settings.workspace.clone(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let request = Request::new(
        RequestId::new(1),
        "project-catalogue",
        "main",
        Command::Invoke {
            name: "resume".into(),
            arguments: String::new(),
        },
    );
    let CommandResult::Events(events) = handler
        .handle(request.clone(), app.view.clone())
        .await
        .unwrap()
    else {
        panic!("Expected session catalogue");
    };
    assert!(
        matches!(&events[0], Event::Choices { choices, .. } if choices.is_empty()),
        "Other projects must not appear in the selector"
    );
    let mut request = request;
    request.command = Command::Invoke {
        name: "resume".into(),
        arguments: "separate".into(),
    };
    assert!(handler.handle(request, app.view.clone()).await.is_err());
    app.close().await.unwrap();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn fresh_launch_new_resume_and_retried_new_preserve_scoped_durable_history() {
    use roomkit::ConversationStore;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let mut settings = settings(project.path(), state.path(), &mock.base_url);
    settings.session = None;
    let app = Application::open(&settings, String::new()).await.unwrap();
    let first = app.view.room.to_string();
    let saved = turn(&app).await.snapshot().cloned().unwrap();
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
    // Wait for the authoritative initial projection before sending commands.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(client.try_recv(), Ok(Event::Snapshot(_))) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let Event::Snapshot(fresh) = command_event(&client, &first, "new", "", 1).await else {
        panic!("Expected a new session");
    };
    assert_ne!(fresh.conversation.as_str(), first);
    assert!(fresh.items.is_empty());
    let second = fresh.conversation.into_inner();
    let Event::Choices { choices, .. } = command_event(&client, &second, "resume", "", 2).await
    else {
        panic!("Expected the selector");
    };
    assert!(
        choices
            .iter()
            .any(|choice| choice.value == first && choice.label == "Inspect the project.")
    );
    assert!(!choices.iter().any(|choice| choice.value == second));
    let before = app
        .kit
        .store()
        .list_rooms(Default::default())
        .await
        .unwrap()
        .len();
    assert!(matches!(
        command_event(&client, &second, "resume", "missing-session", 3).await,
        Event::Reply { error: Some(_), .. }
    ));
    assert_eq!(
        app.kit
            .store()
            .list_rooms(Default::default())
            .await
            .unwrap()
            .len(),
        before
    );
    let Event::Snapshot(restored) = command_event(&client, &second, "resume", &first, 4).await
    else {
        panic!("Expected restored history");
    };
    assert_eq!(restored.items, saved.items);
    assert!(
        matches!(
            command_event(&client, &second, "new", "", 5).await,
            Event::Reply { error: Some(_), .. }
        ),
        "A stale conversation cannot create a room"
    );
    let Event::Snapshot(retried) = command_event(&client, &first, "new", "", 1).await else {
        panic!("Expected retry destination");
    };
    assert_eq!(retried.conversation.as_str(), second);
    assert_eq!(
        app.kit
            .store()
            .list_rooms(Default::default())
            .await
            .unwrap()
            .len(),
        before
    );
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_ne!(app.view.room.as_str(), first);
    assert_eq!(
        app.view.room.as_str(),
        second,
        "An unused draft is reused across launches"
    );
    assert!(app.session().snapshot().await.unwrap().items.is_empty());
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        1,
        "Navigation must not invoke the model"
    );
    app.close().await.unwrap();
    drop(app);
    settings.session = Some(first.clone());
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(app.view.room.as_str(), first);
    assert_eq!(app.session().snapshot().await.unwrap().items, saved.items);
    use roomkit_tui_engine::{CommandHandler, CommandResult};
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: settings.workspace.clone(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let request = Request::new(
        RequestId::new(1),
        "command-1",
        first.as_str(),
        Command::Invoke {
            name: "new".into(),
            arguments: String::new(),
        },
    );
    let CommandResult::Switch(destination) =
        handler.handle(request, app.view.clone()).await.unwrap()
    else {
        panic!("Expected retry destination after restart");
    };
    assert_eq!(destination.room.as_str(), second);
    app.close().await.unwrap();
}

#[tokio::test]
async fn unused_automatic_drafts_are_reused_without_adopting_named_sessions() {
    use roomkit::ConversationStore;
    use roomkit_tui_engine::{CommandHandler, CommandResult};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let mut settings = settings(project.path(), state.path(), &mock.base_url);
    settings.session = None;
    let app = Application::open(&settings, String::new()).await.unwrap();
    let draft = app.view.room.clone();
    crate::sessions::create(
        &app.kit,
        &app.services.sessions,
        &app.profiles,
        app.channel.id(),
        &app.view.agent,
        Some("named-empty"),
        false,
    )
    .await
    .unwrap();
    app.close().await.unwrap();
    drop(app);
    for launch in 0..3 {
        let app = Application::open(&settings, String::new()).await.unwrap();
        assert_eq!(app.view.room, draft);
        let handler = crate::sessions::Sessions {
            kit: app.kit.clone(),
            workspace: settings.workspace.clone(),
            channel: app.channel.id().clone(),
            policy: app.policy.clone(),
            profiles: app.profiles.clone(),
            services: app.services.clone(),
        };
        let request = Request::new(
            RequestId::new(1),
            "empty-new",
            draft.as_str(),
            Command::Invoke {
                name: "new".into(),
                arguments: String::new(),
            },
        );
        let CommandResult::Switch(destination) = handler
            .handle(request.clone(), app.view.clone())
            .await
            .unwrap()
        else {
            panic!("Expected unchanged empty draft");
        };
        assert_eq!(destination.room, draft);
        assert_eq!(
            app.kit
                .store()
                .list_rooms(Default::default())
                .await
                .unwrap()
                .len(),
            2
        );
        assert!(app.session().snapshot().await.unwrap().items.is_empty());
        if launch == 2 {
            turn(&app).await;
            let CommandResult::Switch(retried) =
                handler.handle(request, app.view.clone()).await.unwrap()
            else {
                panic!("Expected retry of the empty-draft command");
            };
            assert_eq!(
                retried.room, draft,
                "A delayed no-op retry must stay a no-op after a message"
            );
        }
        app.close().await.unwrap();
    }
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_ne!(
        app.view.room, draft,
        "A conversation with messages must never be reused as a draft"
    );
    assert_ne!(app.view.room.as_str(), "named-empty");
    assert!(app.session().snapshot().await.unwrap().items.is_empty());
    app.close().await.unwrap();
}

#[tokio::test]
async fn resume_skips_empty_named_sessions_before_applying_the_catalogue_limit() {
    use roomkit_tui_engine::{CommandHandler, CommandResult};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn(&app).await;
    let used = app.view.room.clone();
    let mut current = app.view.clone();
    for index in 0..201 {
        current.room = crate::sessions::create(
            &app.kit,
            &app.services.sessions,
            &app.profiles,
            app.channel.id(),
            &app.view.agent,
            Some(&format!("empty-{index}")),
            false,
        )
        .await
        .unwrap();
    }
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: settings.workspace.clone(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let request = Request::new(
        RequestId::new(1),
        "list-sessions",
        current.room.as_str(),
        Command::Invoke {
            name: "resume".into(),
            arguments: String::new(),
        },
    );
    let CommandResult::Events(events) = handler.handle(request, current).await.unwrap() else {
        panic!("Expected session catalogue");
    };
    let Event::Choices { choices, .. } = &events[0] else {
        panic!("Expected choices")
    };
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].value, used.as_str());
    assert_eq!(choices[0].label, "Inspect the project.");
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
    app.close().await.unwrap();
}
