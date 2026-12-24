//! The sidebar lists what this conversation's agents changed, including shell
//! effects, and the list returns with the conversation.
use super::*;
use roomkit_tui::protocol::{SidebarContent, SidebarSection};
use roomkit_tui_engine::{CommandHandler, CommandResult};

async fn files(app: &Application) -> SidebarSection {
    let (sidebar, _) = app.profiles.sidebar(&app.view).await;
    sidebar
        .sections
        .into_iter()
        .find(|section| section.title == "Files")
        .unwrap()
}

fn rows(section: &SidebarSection) -> Vec<(String, String)> {
    let SidebarContent::Entries { entries } = &section.content else {
        panic!("Expected file entries");
    };
    entries
        .iter()
        .map(|entry| (entry.label.clone(), entry.detail.clone()))
        .collect()
}

#[tokio::test]
async fn sidebar_lists_tool_and_shell_changes_and_they_return_with_the_session() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("old.txt"), "before").unwrap();
    std::fs::write(root.path().join("keep.txt"), "kept").unwrap();
    std::fs::write(root.path().join("notes.md"), "# Notes").unwrap();
    let mock = Mock::start(vec![
        ("write", json!({"path":"new.txt","content":"new"})),
        (
            "edit",
            json!({"path":"old.txt","old_text":"before","new_text":"after"}),
        ),
        ("read", json!({"path":"notes.md"})),
        (
            "shell",
            json!({"command":"printf made > made.txt; rm keep.txt"}),
        ),
    ])
    .await;
    let mut settings = settings(root.path(), state.path(), &mock.base_url);
    settings.mode = crate::permissions::Mode::Yolo;
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(
        rows(&files(&app).await),
        [("No files changed".into(), String::new())]
    );
    let session = turn(&app).await;
    let failed: Vec<_> = session
        .snapshot()
        .unwrap()
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Tool { call, .. } if call.state != ToolState::Succeeded => Some(&call.name),
            _ => None,
        })
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    let expected: [(String, String); 5] = [
        ("made.txt".into(), "Created · shell".into()),
        ("keep.txt".into(), "Deleted · shell".into()),
        ("old.txt".into(), "Modified".into()),
        ("new.txt".into(), "Created".into()),
        ("1 file read".into(), String::new()),
    ];
    assert_eq!(rows(&files(&app).await), expected);

    // /files lists everything, including the files only read.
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
        "files",
        app.view.room.as_str(),
        Command::Invoke {
            name: "files".into(),
            arguments: String::new(),
        },
    );
    let Ok(CommandResult::Events(events)) = handler.handle(request, app.view.clone()).await else {
        panic!("Expected the files panel");
    };
    let Some(Event::Panel { panel, .. }) = events.first() else {
        panic!("Expected a panel: {events:?}");
    };
    assert!(panel.body.contains("Changed (4)") && panel.body.contains("Read only (1)"));
    assert!(panel.body.contains("  notes.md"), "{}", panel.body);
    app.close().await.unwrap();
    drop(app);

    // The list is stored with the conversation and returns when it is resumed.
    let resumed = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(rows(&files(&resumed).await), expected);
    resumed.close().await.unwrap();
}

/// Closing the application cuts a running shell call: what it changed is
/// recorded before the engine closes its store, and returns with the session.
#[tokio::test]
async fn a_shell_call_the_close_cuts_keeps_what_it_changed() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    // Enough files that comparing the project outlasts the engine's close.
    let many = root.path().join("many");
    std::fs::create_dir(&many).unwrap();
    for index in 0..5000 {
        std::fs::write(many.join(index.to_string()), "").unwrap();
    }
    let mock = Mock::start(vec![(
        "shell",
        json!({"command":"printf made > made.txt; sleep 30"}),
    )])
    .await;
    let mut settings = settings(root.path(), state.path(), &mock.base_url);
    settings.mode = crate::permissions::Mode::Yolo;
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let task = tokio::spawn(app.session().run(host));
    assert!(matches!(event(&client).await, Event::Snapshot(_)));
    command(
        &client,
        1,
        app.view.room.as_str(),
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Make a file".into(),
        },
    );
    tokio::time::timeout(Duration::from_secs(30), async {
        while !root.path().join("made.txt").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    app.close().await.unwrap();
    drop(client);
    let _ = task.await;
    drop(app);
    let resumed = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(
        rows(&files(&resumed).await),
        [("made.txt".into(), "Created · shell".into())]
    );
    resumed.close().await.unwrap();
}

#[tokio::test]
async fn local_approval_is_bound_to_the_previewed_file_or_its_absence() {
    use roomkit_tui::protocol::Decision;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let old = root.path().join("old.txt");
    let new = root.path().join("new.txt");
    let patch = root.path().join("patch.txt");
    std::fs::write(&old, "before\n").unwrap();
    let mock = Mock::start(vec![
        (
            "edit",
            json!({"path":"old.txt","old_text":"before","new_text":"after"}),
        ),
        (
            "write",
            json!({"path":"new.txt","content":"replace","overwrite":true,"_roomkit_intent":"Enregistrer le résumé de la réunion."}),
        ),
        (
            "patch",
            json!({"dry_run":false,"changes":[{"op":"add","path":"patch.txt","content":"added"}]}),
        ),
    ])
    .await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let task = tokio::spawn(app.session().run(host));
    event(&client).await;
    command(
        &client,
        1,
        "main",
        Command::Submit {
            agent: "code".into(),
            text: "Review changes".into(),
        },
    );
    for (step, expected) in ["+after", "+replace", "+added"].iter().enumerate() {
        let permission = approval(&client).await;
        assert!(
            permission.detail.contains(expected),
            "{}",
            permission.detail
        );
        let decision = match step {
            0 => {
                assert!(
                    permission.detail.contains("-before")
                        && permission.detail.contains("expected_revision")
                );
                // The old text still matches, but the rest of the file changed.
                std::fs::write(&old, "before\nconcurrent\n").unwrap();
                Decision::Allow
            }
            1 => {
                assert!(
                    permission
                        .detail
                        .contains("Enregistrer le résumé de la réunion."),
                    "{}",
                    permission.detail
                );
                // The preview pinned this request to a creation even though the
                // original tool call allowed replacement.
                assert!(permission.detail.contains("creates a new file on disk"));
                assert!(!permission.detail.contains("_roomkit_intent"));
                assert!(!new.exists());
                std::fs::write(&new, "concurrent").unwrap();
                Decision::Allow
            }
            _ => {
                assert!(!patch.exists());
                Decision::Deny
            }
        };
        command(
            &client,
            step as u64 + 2,
            "main",
            Command::Decide {
                permission: permission.id,
                decision,
            },
        );
    }
    while !matches!(event(&client).await, Event::RunFinished { .. }) {}
    assert_eq!(
        std::fs::read_to_string(old).unwrap(),
        "before\nconcurrent\n"
    );
    assert_eq!(std::fs::read_to_string(new).unwrap(), "concurrent");
    assert!(!patch.exists());
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn optional_file_tools_report_the_net_change_and_refresh_the_explorer() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("original"), "example").unwrap();
    let mock = Mock::start(vec![
        ("make_directory", json!({"path":"out"})),
        (
            "copy",
            json!({"source":"original", "destination":"out/draft"}),
        ),
        (
            "move",
            json!({"source":"out/draft", "destination":"out/final"}),
        ),
    ])
    .await;
    let mut config = settings(root.path(), state.path(), &mock.base_url);
    config.mode = crate::permissions::Mode::Yolo;
    let mut app = Application::open(&config, String::new()).await.unwrap();
    edit_profile(
        &mut app,
        "agents",
        "edit:code",
        &[("tools", "make_directory, copy, move, trash")],
    )
    .await;
    let mut updates = app.profiles.resources.files.file_updates();
    turn(&app).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("out/final")).unwrap(),
        "example"
    );
    assert!(!root.path().join("out/draft").exists());
    assert!(root.path().join("original").exists());
    assert_eq!(
        updates().unwrap(),
        ["out", "out/draft", "out/draft", "out/final"]
    );
    assert_eq!(
        rows(&files(&app).await),
        [
            ("out/final".into(), "Created".into()),
            ("out/".into(), "Created".into())
        ]
    );
    let CommandResult::Events(events) = app
        .profiles
        .resources
        .files
        .panel(&app.view, "")
        .await
        .unwrap()
    else {
        panic!("Expected desktop file panel")
    };
    let [Event::Panel { panel, .. }] = events.as_slice() else {
        panic!("Expected a panel")
    };
    assert_eq!(panel.actions[0].value, "open:out/final");
    app.close().await.unwrap();
}
