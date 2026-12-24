use super::*;
use roomkit_tools_process::{ProcessStartInput, ProcessState};
use roomkit_tui::protocol::{BackgroundStatus, Item, PanelSpec};
use roomkit_tui_engine::{CommandHandler, CommandResult};
use tokio_util::sync::CancellationToken;

async fn panel(app: &Application, args: &str) -> std::result::Result<PanelSpec, String> {
    let result = app
        .profiles
        .processes
        .handle(&app.kit, app.channel.id(), &app.view, args)
        .await?;
    let CommandResult::Events(events) = result else {
        panic!("Expected panel events");
    };
    events
        .into_iter()
        .find_map(|e| match e {
            Event::Panel { panel, .. } => Some(panel),
            _ => None,
        })
        .ok_or("Missing panel".into())
}

fn action(panel: &PanelSpec, suffix: &str) -> String {
    panel
        .actions
        .iter()
        .find(|a| a.value.ends_with(suffix))
        .unwrap()
        .value
        .clone()
}

async fn badge(
    rx: &mut tokio::sync::watch::Receiver<Vec<Event>>,
    contains: &str,
) -> BackgroundStatus {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let found = rx.borrow_and_update().iter().find_map(|e| match e {
                Event::BackgroundChanged {
                    status: Some(s), ..
                } if s.label.contains(contains) => Some(s.clone()),
                _ => None,
            });
            if let Some(status) = found {
                return status;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}

/// Wait until the published exit warning reads `expected`. The observer may
/// publish once per process start, so an earlier count can come first.
async fn exit_warning(rx: &mut tokio::sync::watch::Receiver<Vec<Event>>, expected: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let warned = rx.borrow_and_update().iter().any(|event| {
                matches!(event, Event::ExitWarning { text: Some(text), .. } if text == expected)
            });
            if warned {
                return;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
}

async fn no_badge(rx: &mut tokio::sync::watch::Receiver<Vec<Event>>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if rx
                .borrow_and_update()
                .iter()
                .any(|event| matches!(event, Event::BackgroundChanged { status: None, .. }))
            {
                return;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn monitor_observes_actual_lifecycle_filters_owners_and_rejects_old_actions() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: root.path().into(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    assert!(handler.allow_while_busy("processes"));
    let mut updates = handler.subscribe(app.view.clone()).unwrap();
    let manager = &app.profiles.resources.processes;
    let owner = serde_json::to_string(&(app.view.room.as_str(), app.view.agent.as_str())).unwrap();
    let cancel = CancellationToken::new();
    let process = manager
        .start(
            Some(&owner),
            ProcessStartInput::new("printf 'stdout marker'; printf 'stderr marker' >&2; cat"),
            &cancel,
        )
        .await
        .unwrap()
        .data;
    let hidden = manager
        .start(
            Some("[\"unbound-room\",\"other-agent\"]"),
            ProcessStartInput::new("cat"),
            &cancel,
        )
        .await
        .unwrap()
        .data;
    assert_eq!(
        badge(&mut updates, "running").await.label,
        "Processes: 1 running"
    );
    // Exiting stops every process, including one this view cannot see.
    exit_warning(&mut updates, "2 running processes will be stopped").await;
    let sidebar = app.profiles.sidebar(&app.view).await.0;
    let processes = sidebar
        .sections
        .iter()
        .find(|s| s.title == "Processes")
        .unwrap();
    let roomkit_tui::protocol::SidebarContent::Entries { entries } = &processes.content else {
        panic!("Expected process entries");
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].action.as_ref().unwrap().arguments,
        process.process_id
    );
    assert!(
        !serde_json::to_string(&sidebar)
            .unwrap()
            .contains(&hidden.process_id)
    );
    let list = panel(&app, "").await.unwrap();
    assert_eq!(list.actions.len(), 1);
    assert!(list.actions[0].description.contains("This conversation"));
    assert!(list.actions[0].label.starts_with("printf"));
    assert!(!list.actions[0].label.contains(&process.process_id));
    assert!(
        !list
            .actions
            .iter()
            .any(|a| a.value.ends_with(&format!("open:{}", hidden.process_id)))
    );
    let open = action(&list, &format!("open:{}", process.process_id));
    let detail = panel(&app, &open).await.unwrap();
    assert!(detail.body.contains("Command:") && detail.body.contains("Agent: "));
    // The directory is relative to the workspace, `.` for its root.
    assert!(detail.body.contains("\nDirectory: .\n"), "{}", detail.body);
    let stop = action(&detail, ":stop");
    assert!(
        panel(&app, &open).await.is_err(),
        "Old panel navigation must be rejected"
    );
    // A different view cannot reuse this action even though it shares the manager.
    let mut other = app.view.clone();
    other.agent = ChannelId::new("another-agent").unwrap();
    assert!(
        app.profiles
            .processes
            .handle(&app.kit, app.channel.id(), &other, &stop)
            .await
            .is_err()
    );
    let stopped = panel(&app, &stop).await.unwrap();
    assert!(stopped.title.contains("Stopped"));
    assert!(stopped.body.contains("stdout marker") && stopped.body.contains("stderr marker"));
    no_badge(&mut updates).await;
    exit_warning(&mut updates, "1 running process will be stopped").await;
    let sidebar = app.profiles.sidebar(&app.view).await.0;
    let serialized = serde_json::to_string(&sidebar).unwrap();
    assert!(serialized.contains("No running processes"));
    assert!(!serialized.contains(&process.process_id));
    let jobs = manager.observe().await;
    assert_eq!(
        jobs.iter()
            .find(|p| p.status.process_id == hidden.process_id)
            .unwrap()
            .status
            .state,
        ProcessState::Running
    );
    assert!(
        panel(&app, &stop).await.is_err(),
        "Repeated stop cannot act on a fresh panel"
    );
    let list = panel(&app, &action(&stopped, ":list")).await.unwrap();
    assert_eq!(list.actions.len(), 1);
    assert_eq!(list.empty_title.as_deref(), Some("No running processes"));
    assert!(!list.body.contains(&process.process_id));
    assert!(
        panel(&app, &hidden.process_id).await.is_err(),
        "Direct output access must still enforce conversation access"
    );
    // History opens the retained output without knowing an ID. Direct links still work.
    let history = panel(&app, &action(&list, ":finished")).await.unwrap();
    assert_eq!(
        history.actions[0].setting.as_ref().unwrap().status,
        "Stopped"
    );
    assert!(
        !history
            .actions
            .iter()
            .any(|a| a.value.ends_with(&format!("open:{}", hidden.process_id)))
    );
    let retained = panel(
        &app,
        &action(&history, &format!("open:{}", process.process_id)),
    )
    .await
    .unwrap();
    assert!(
        retained
            .actions
            .iter()
            .any(|a| a.label == "Back to finished processes")
    );
    let retained = panel(&app, &process.process_id).await.unwrap();
    assert!(retained.body.contains("stdout marker"));
    let list = panel(&app, &action(&retained, ":forget")).await.unwrap();
    assert_eq!(list.empty_title.as_deref(), Some("No finished processes"));
    app.profiles
        .processes
        .handle(&app.kit, app.channel.id(), &app.view, &list.dismiss)
        .await
        .unwrap();
    drop(updates);
    tokio::time::timeout(Duration::from_secs(2), async {
        while Arc::strong_count(&app.profiles.processes) != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        mock.requests.lock().unwrap().is_empty(),
        "Human controls must not prompt the model"
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn monitor_pages_output_without_consuming_it_and_does_not_tick_when_closed() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let manager = &app.profiles.resources.processes;
    let mut updates = app.profiles.processes.subscribe(
        app.kit.clone(),
        app.channel.id().clone(),
        app.view.clone(),
        app.profiles.resources.tasks.clone(),
    );
    let owner = serde_json::to_string(&(app.view.room.as_str(), app.view.agent.as_str())).unwrap();
    let p = manager.start(Some(&owner), ProcessStartInput::new("printf FIRST; i=0; while [ $i -lt 5000 ]; do printf .; i=$((i+1)); done; printf LAST; cat"), &CancellationToken::new()).await.unwrap().data;
    badge(&mut updates, "running").await;
    let list = panel(&app, "").await.unwrap();
    assert_eq!(list.actions.len(), 1);
    manager
        .write(
            Some(&owner),
            roomkit_tools_process::ProcessWriteInput {
                process_id: p.process_id.clone(),
                text: String::new(),
                close_stdin: true,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    // The list updates itself on natural exit, without reopening it or a model turn.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if updates.borrow_and_update().iter().any(|event| {
                matches!(event,
                    Event::PanelUpdated { panel, .. } if panel.id == list.id
                        && panel.empty_title.as_deref() == Some("No running processes")
                        && panel.actions.len() == 1 && panel.actions[0].value.ends_with(":finished")
                )
            }) {
                break;
            }
            updates.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    no_badge(&mut updates).await;
    let tail = panel(&app, &p.process_id).await.unwrap();
    assert!(tail.body.contains("LAST") && !tail.body.contains("\nFIRST"));
    let first = panel(&app, &action(&tail, ":first")).await.unwrap();
    assert!(first.body.contains("\nFIRST") && first.body.contains("more available"));
    let next = panel(&app, &action(&first, ":next")).await.unwrap();
    assert!(next.body.contains("LAST"));
    assert!(!next.actions.iter().any(|a| a.value.ends_with(":next")));
    let previous = panel(&app, &action(&next, ":previous")).await.unwrap();
    assert!(previous.body.contains("\nFIRST") && previous.body.contains("Fixed output page"));
    let tail = panel(&app, &action(&previous, ":tail")).await.unwrap();
    assert!(tail.body.contains("Final output") && tail.body.contains("LAST"));
    app.profiles
        .processes
        .handle(&app.kit, app.channel.id(), &app.view, &tail.dismiss)
        .await
        .unwrap();
    // Wait until the observer acknowledges dismissal; thereafter no timer runs.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !updates
                .borrow_and_update()
                .iter()
                .any(|event| matches!(event, Event::PanelUpdated { .. }))
            {
                break;
            }
            updates.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(1200), updates.changed())
            .await
            .is_err()
    );
    drop(updates);
    app.close().await.unwrap();
}

/// The first request the model was sent that holds `text`, as JSON text,
/// within five seconds.
async fn asked_about(mock: &Mock, text: &str) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let found = mock
                .requests
                .lock()
                .unwrap()
                .iter()
                .map(Value::to_string)
                .find(|request| request.contains(text));
            if let Some(request) = found {
                return request;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the model was never told {text:?}"))
}

/// The owner key the tools file the view's agent's jobs under.
fn view_owner(app: &Application) -> String {
    serde_json::to_string(&(app.view.room.as_str(), app.view.agent.as_str())).unwrap()
}

#[tokio::test]
async fn an_agent_is_told_when_its_background_jobs_end() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let owner = view_owner(&app);
    let cancel = CancellationToken::new();
    let resources = &app.profiles.resources;
    let mut view = app.profiles.processes.subscribe(
        app.kit.clone(),
        app.channel.id().clone(),
        app.view.clone(),
        resources.tasks.clone(),
    );
    resources
        .processes
        .start(
            Some(&owner),
            ProcessStartInput::new("sleep 0.2; exit 3"),
            &cancel,
        )
        .await
        .unwrap();
    asked_about(
        &mock,
        "Background process p1 (`sleep 0.2; exit 3`) exited with code 3 after",
    )
    .await;
    completion_line(&mut view, "Background process p1 exited with code 3").await;
    // What a shell command leaves in the background is followed too.
    let command = "sleep 0.3 >/dev/null 2>&1 &";
    let input = roomkit_tools_process::ShellInput::new(command);
    resources
        .shell
        .shell_owned(&owner, input, &cancel)
        .await
        .unwrap();
    asked_about(
        &mock,
        &format!("The background jobs of the shell command `{command}` ended after"),
    )
    .await;
    completion_line(&mut view, "Shell background jobs finished").await;
    app.close().await.unwrap();
}

async fn completion_line(rx: &mut tokio::sync::watch::Receiver<Vec<Event>>, expected: &str) {
    tokio::time::timeout(
        Duration::from_secs(5),
        rx.wait_for(|batch| {
            batch.iter().any(|event| match event {
                Event::Item {
                    item: Item::Message(message),
                    ..
                } => message.text.contains(expected),
                _ => false,
            })
        }),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test]
async fn a_shell_command_in_the_background_is_a_listed_process_of_its_agent() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let owner = view_owner(&app);
    let cancel = CancellationToken::new();
    let resources = &app.profiles.resources;
    // Started there at once.
    let server = roomkit_tools_process::ShellInput {
        run_in_background: true,
        ..roomkit_tools_process::ShellInput::new("sleep 0.3; echo served")
    };
    let started = resources
        .shell
        .shell_owned(&owner, server, &cancel)
        .await
        .unwrap();
    assert_eq!(started.data.process_id.as_deref(), Some("p1"));
    // Moved there, still running at its timeout, rather than stopped.
    // Git's `sh` starts slowly on Windows.
    let (timeout, command) = if cfg!(windows) {
        (3000, "echo compiling; sleep 5; echo built")
    } else {
        (100, "echo compiling; sleep 0.5; echo built")
    };
    let build = roomkit_tools_process::ShellInput {
        timeout_ms: std::num::NonZeroU64::new(timeout),
        ..roomkit_tools_process::ShellInput::new(command)
    };
    let moved = resources
        .shell
        .shell_owned(&owner, build, &cancel)
        .await
        .unwrap();
    assert_eq!(moved.data.process_id.as_deref(), Some("p2"));
    assert_eq!(moved.data.stdout.text, "compiling\n");
    // Listed with the agent's own processes, as /processes shows them.
    let listed = resources.processes.observe().await;
    let commands: Vec<_> = listed.iter().map(|job| job.command.as_str()).collect();
    assert_eq!(commands, ["sleep 0.3; echo served", command]);
    assert!(
        listed
            .iter()
            .all(|job| job.owner.as_deref() == Some(owner.as_str()))
    );
    asked_about(
        &mock,
        &format!("Background process p2 (`{command}`) exited with code 0 after"),
    )
    .await;
    app.close().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn closing_the_application_stops_what_a_shell_command_left_running() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(root.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let input =
        roomkit_tools_process::ShellInput::new("sleep 30 >/dev/null 2>&1 & echo $! > job.pid");
    let result = app
        .profiles
        .resources
        .shell
        .shell_owned(&view_owner(&app), input, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.data.exit_code, Some(0), "{}", result.text);
    let pid = std::fs::read_to_string(root.path().join("job.pid")).unwrap();
    let running = || {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .status()
            .unwrap()
            .success()
    };
    assert!(running(), "the job outlives its command");
    app.close().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while running() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("closing the application did not stop the job"));
}

/// The finished processes of other conversations never keep a conversation
/// from starting one, nor their stored outputs from keeping its own: four
/// conversations holding eight finished jobs each fill the session and the
/// output store, and a fifth still starts a process whose output is kept.
#[tokio::test]
async fn a_conversation_starts_a_process_in_a_session_others_filled() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let cancel = &tokio_util::sync::CancellationToken::new();
    let processes = &app.profiles.resources.processes;
    let start = |conversation: String| {
        let owner = serde_json::to_string(&(conversation, "code")).unwrap();
        let input = roomkit_tools_process::ProcessStartInput::new("true");
        async move { processes.start(Some(&owner), input, cancel).await }
    };
    for conversation in 0..4 {
        for _ in 0..8 {
            start(format!("room-{conversation}")).await.unwrap();
        }
    }
    // Every one of the 32 has finished.
    tokio::time::timeout(Duration::from_secs(5), async {
        let running = roomkit_tools_process::ProcessState::Running;
        while processes
            .observe()
            .await
            .iter()
            .any(|job| job.status.state == running)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let fifth = start("room-new".to_owned()).await.unwrap().data;
    // Its output is kept too, in a store the 64 archives of the others filled.
    for archive in [fifth.stdout_archive, fifth.stderr_archive] {
        let error = archive.and_then(|archive| archive.error);
        assert_eq!(error, None);
    }
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_live_job_can_be_rechecked_then_awaited_and_read_in_one_turn() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let status = ("process_status", json!({"process_id":"p1"}));
    let read = ("process_read", json!({"process_id":"p1"}));
    let mock = Mock::start(vec![
        ("process_start", json!({"command":"cat"})),
        status.clone(),
        status.clone(),
        status.clone(),
        read.clone(),
        read.clone(),
        read.clone(),
        status,
        (
            "process_write",
            json!({"process_id":"p1","text":"completed marker\n","close_stdin":true}),
        ),
        (
            "process_status",
            json!({"process_id":"p1","wait_for_exit":true}),
        ),
        read,
    ])
    .await;
    let mut settings = settings(root.path(), state.path(), &mock.base_url);
    settings.mode = crate::permissions::Mode::Yolo;
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn(&app).await;
    app.close().await.unwrap();
    let requests = mock.requests.lock().unwrap();
    let request = &requests[11];
    let answers: Vec<_> = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(answers.len(), 11);
    for reply in &answers[1..8] {
        assert!(reply.contains("state=running"), "{reply}");
    }
    assert!(answers[3].contains("last three tool rounds"));
    assert!(!answers[7].contains("last three tool rounds"));
    assert!(answers[9].contains("exit_code=0"), "{:?}", answers[9]);
    assert!(answers[10].contains("completed marker"));
    let schema = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["function"]["name"] == "process_status")
        .unwrap();
    assert_eq!(
        schema["function"]["parameters"]["properties"]["wait_for_exit"]["type"],
        "boolean"
    );
}
