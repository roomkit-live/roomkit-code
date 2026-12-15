//! Tool approvals and mode changes during a pending decision.
use super::*;

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn ask_gates_real_changes_and_yolo_never_auto_approves_an_existing_request() {
    use roomkit_tui::protocol::Decision;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let source = project.path().join("source.txt");
    std::fs::write(&source, "before\n").unwrap();
    let mock = Mock::start(vec![
        ("write", json!({"path":"denied.txt", "content":"never"})),
        ("edit", json!({"path":"source.txt", "old_text":"before", "new_text":"after"})),
        ("patch", json!({"changes":[{"op":"add", "path":"preview.txt", "content":"preview"}]})),
        ("patch", json!({"dry_run":false, "changes":[{"op":"add", "path":"applied.txt", "content":"applied"}]})),
        ("write", json!({"path":"yolo.txt", "content":"automatic"})),
        ("shell", json!({"command":"printf 'tested' > shell.txt; printf 'test output'"})),
    ]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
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
    let Event::Snapshot(initial) = event(&client).await else {
        panic!("Expected snapshot");
    };
    assert_eq!(initial.mode.unwrap().selected, "ask");
    command(
        &client,
        1,
        "main",
        Command::Submit {
            agent: "code".into(),
            text: "Change the fixture".into(),
        },
    );
    let denied = approval(&client).await;
    assert!(denied.detail.contains("denied.txt") && denied.detail.contains("never"));
    assert!(!project.path().join("denied.txt").exists());
    // Incorrect room identity cannot approve an otherwise valid request.
    command(
        &client,
        2,
        "another-room",
        Command::Decide {
            permission: denied.id.clone(),
            decision: Decision::Allow,
        },
    );
    assert!(refused(&client, 2).await);
    assert!(!project.path().join("denied.txt").exists());
    command(
        &client,
        3,
        "main",
        Command::Decide {
            permission: denied.id.clone(),
            decision: Decision::Deny,
        },
    );
    let edit = approval(&client).await;
    assert!(edit.detail.contains("before") && edit.detail.contains("after"));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "before\n");
    command(
        &client,
        4,
        "main",
        Command::Invoke {
            name: "mode".into(),
            arguments: "yolo".into(),
        },
    );
    // The command's report, or the live updates restating the new mode, and
    // the command's reply: the mode shows before the running turn is told.
    let (mut changed, mut replied) = (false, false);
    while !(changed && replied) {
        match event(&client).await {
            Event::ModeChanged { mode, .. } if mode.selected == "yolo" => changed = true,
            Event::Reply { request, .. } if request == RequestId::new(4) => replied = true,
            _ => {}
        }
    }
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "before\n",
        "Mode changes do not resolve existing approvals"
    );
    assert_eq!(mock.requests.lock().unwrap().len(), 2);
    // A previous answer cannot be replayed against a new action.
    command(
        &client,
        5,
        "main",
        Command::Decide {
            permission: denied.id,
            decision: Decision::Allow,
        },
    );
    assert!(refused(&client, 5).await);
    command(
        &client,
        6,
        "main",
        Command::Decide {
            permission: edit.id,
            decision: Decision::Allow,
        },
    );
    loop {
        match event(&client).await {
            Event::PermissionRequested { .. } => panic!("Yolo must not ask for subsequent calls"),
            Event::RunFinished { outcome, .. } => {
                assert_eq!(outcome, RunOutcome::Completed);
                break;
            }
            _ => {}
        }
    }
    assert!(!project.path().join("denied.txt").exists());
    assert!(!project.path().join("preview.txt").exists());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "after\n");
    assert_eq!(
        std::fs::read_to_string(project.path().join("applied.txt")).unwrap(),
        "applied"
    );
    assert_eq!(
        std::fs::read_to_string(project.path().join("yolo.txt")).unwrap(),
        "automatic"
    );
    assert_eq!(
        std::fs::read_to_string(project.path().join("shell.txt")).unwrap(),
        "tested"
    );
    command(
        &client,
        7,
        "main",
        Command::Invoke {
            name: "mode".into(),
            arguments: "ask".into(),
        },
    );
    loop {
        if let Event::ModeChanged { mode, .. } = event(&client).await
            && mode.selected == "ask"
        {
            break;
        }
    }
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let snapshot = app.session().snapshot().await.unwrap();
    assert_eq!(snapshot.mode.unwrap().selected, "ask");
    assert!(snapshot.items.iter().any(|item| matches!(item, Item::Tool {call, ..} if call.name == "write" && call.state == ToolState::Denied)));
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        7,
        "Restoration never reexecutes the changes"
    );
    app.close().await.unwrap();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn ask_shell_and_patch_require_approval_but_patch_preview_does_not() {
    use roomkit_tui::protocol::Decision;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        (
            "patch",
            json!({"changes":[{"op":"add", "path":"file", "content":"new"}]}),
        ),
        (
            "patch",
            json!({"dry_run":false, "changes":[{"op":"add", "path":"file", "content":"new"}]}),
        ),
        ("shell", json!({"command":"printf 'approved' > shell.txt"})),
    ])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let task = tokio::spawn(app.session().run(host));
    event(&client).await;
    command(
        &client,
        1,
        "main",
        Command::Submit {
            agent: "code".into(),
            text: "Test changes".into(),
        },
    );
    let patch = approval(&client).await;
    assert_eq!(patch.title, "Allow patch?");
    assert!(patch.detail.contains("\"dry_run\": false"));
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        2,
        "Preview did not wait for approval"
    );
    assert!(!project.path().join("file").exists());
    command(
        &client,
        2,
        "main",
        Command::Decide {
            permission: patch.id,
            decision: Decision::Deny,
        },
    );
    let shell = approval(&client).await;
    assert_eq!(shell.title, "Allow shell?");
    assert!(shell.detail.contains("printf") && shell.detail.contains("not sandboxed"));
    assert!(!project.path().join("shell.txt").exists());
    command(
        &client,
        3,
        "main",
        Command::Decide {
            permission: shell.id,
            decision: Decision::Allow,
        },
    );
    loop {
        if matches!(event(&client).await, Event::OperationFinished { .. }) {
            break;
        }
    }
    assert!(!project.path().join("file").exists());
    assert_eq!(
        std::fs::read_to_string(project.path().join("shell.txt")).unwrap(),
        "approved"
    );
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let snapshot = app.session().snapshot().await.unwrap();
    let mut decisions = Vec::new();
    for (index, item) in snapshot.items.iter().enumerate() {
        if let Item::Approval(receipt) = item {
            let Item::Tool { call, .. } = &snapshot.items[index - 1] else {
                panic!("Restored decisions must remain beside their concrete tool calls");
            };
            decisions.push((call.name.as_str(), call.state, receipt.decision));
        }
    }
    assert_eq!(
        decisions,
        [
            ("patch", ToolState::Denied, Decision::Deny),
            ("shell", ToolState::Succeeded, Decision::Allow),
        ]
    );
    assert!(
        matches!(snapshot.items.last(), Some(Item::Message(m)) if m.text == "Project inspection complete.")
    );
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        4,
        "Resuming must not execute tools again"
    );
    app.close().await.unwrap();
}
