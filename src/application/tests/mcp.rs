mod delivery;
mod older;
mod paste;

use super::*;
use roomkit_tui::{
    Client,
    protocol::{Decision, FormValues},
};
use roomkit_tui_engine::CommandResult;

fn request(app: &Application, command: Command) -> Request {
    Request::new(
        RequestId::new(80),
        "mcp-configuration",
        app.view.room.as_str(),
        command,
    )
}
async fn invoke(app: &Application, arguments: &str) -> std::result::Result<CommandResult, String> {
    app.profiles
        .mcp(
            &app.kit,
            request(
                app,
                Command::Invoke {
                    name: "mcp".into(),
                    arguments: arguments.into(),
                },
            ),
            app.view.clone(),
        )
        .await
}
async fn stdio_form(
    app: &Application,
    root: &std::path::Path,
    id: &str,
    mode: &str,
    timeout: &str,
    edit: bool,
) -> Command {
    let script = root.join("fake_mcp.py");
    std::fs::write(&script, include_str!("mcp_server.py")).unwrap();
    let CommandResult::Events(events) = invoke(
        app,
        &if edit {
            format!("edit {id}")
        } else {
            "add".into()
        },
    )
    .await
    .unwrap() else {
        panic!("Expected form")
    };
    let Event::Form { form, .. } = &events[0] else {
        panic!("Expected form")
    };
    assert!(form.fields.iter().any(|f| f.name == "command"));
    assert!(!form.fields.iter().any(|f| f.name == "id"));
    let mut draft = FormValues::new();
    draft.insert("label", id);
    draft.insert("next", "advanced");
    let change = Command::SubmitForm {
        name: "mcp".into(),
        form: form.id.clone(),
        values: Box::new(draft),
    };
    let CommandResult::Events(events) = app
        .profiles
        .mcp(&app.kit, request(app, change), app.view.clone())
        .await
        .unwrap()
    else {
        panic!("Expected advanced form")
    };
    let Event::Form { form, .. } = &events[0] else {
        panic!("Expected advanced form")
    };
    let args = json!([
        script,
        mode,
        root.join(format!("{id}.pid")),
        root.join(format!("{id}.trace"))
    ])
    .to_string();
    let values = [
        ("label", id),
        ("program", "python3"),
        ("args", &args),
        ("timeout", timeout),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect::<FormValues>();
    Command::SubmitForm {
        name: "mcp".into(),
        form: form.id.clone(),
        values: Box::new(values),
    }
}
#[tokio::test]
async fn replacing_an_mcp_form_and_a_profile_confirmation_rejects_their_stale_replies() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(workspace.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let stale = stdio_form(&app, workspace.path(), "old", "ok", "3", false).await;
    let agents = |args: &str| Command::Invoke {
        name: "agents".into(),
        arguments: args.into(),
    };
    let CommandResult::Events(events) = profile_command(&app, agents("delete code")).await.unwrap()
    else {
        panic!("Expected deletion confirmation");
    };
    let Event::Choices { choices, .. } = &events[0] else {
        panic!("Expected deletion choices");
    };
    let delete = agents(&choices[1].value);
    assert!(
        app.profiles
            .mcp(&app.kit, request(&app, stale), app.view.clone())
            .await
            .is_err()
    );

    let current = stdio_form(&app, workspace.path(), "current", "ok", "3", false).await;
    assert!(profile_command(&app, delete).await.is_err());
    assert!(
        app.profiles
            .mcp(&app.kit, request(&app, current), app.view.clone())
            .await
            .is_ok()
    );
    assert!(!app.profiles.tools("code").await.is_empty());
    app.close().await.unwrap();
}

#[tokio::test]
async fn an_agent_form_keeps_its_opening_revision_through_an_mcp_refresh() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let setup = stdio_form(&app, root.path(), "gated", "gated", "15", false).await;
    let (client, session) = attach(&app, root.path()).await;
    command(&client, 95, app.view.room.as_str(), setup);
    while !matches!(event(&client).await, Event::RunStarted { .. }) {}

    let edit = Command::Invoke {
        name: "agents".into(),
        arguments: "edit:code".into(),
    };
    let CommandResult::Events(events) = profile_command(&app, edit).await.unwrap() else {
        panic!("Expected agent editor");
    };
    let Event::Form { form, .. } = &events[0] else {
        panic!("Expected agent form")
    };
    let submit = Command::SubmitForm {
        name: form.command.clone(),
        form: form.id.clone(),
        values: Box::new(
            form.fields
                .iter()
                .map(|f| (f.name.clone(), f.value.clone()))
                .collect(),
        ),
    };
    let file = app._storage.database.with_file_name("agents.json");
    let mut updated: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    updated["agents"]["code"]["label"] = "Edited elsewhere".into();
    std::fs::write(&file, serde_json::to_vec(&updated).unwrap()).unwrap();
    std::fs::write(root.path().join("gated.ready"), b"").unwrap();
    assert_eq!(finish(&client, 95).await.0, RunOutcome::Completed);

    let error = profile_command(&app, submit).await.unwrap_err();
    assert!(error.to_string().contains("Profiles changed"), "{error}");
    let saved: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(saved["agents"]["code"]["label"], "Edited elsewhere");
    drop(client);
    session.await.unwrap().unwrap();
    app.close().await.unwrap();
}

pub(super) async fn configure(
    app: &Application,
    root: &std::path::Path,
    id: &str,
    mode: &str,
    timeout: &str,
) -> (RunOutcome, Vec<Event>) {
    let form = stdio_form(app, root, id, mode, timeout, false).await;
    assert!(
        !root.join(format!("{id}.pid")).exists(),
        "Opening the form must not start a server"
    );
    execute_command(app, root, form).await
}

async fn attach(
    app: &Application,
    root: &std::path::Path,
) -> (
    Client,
    tokio::task::JoinHandle<std::result::Result<(), roomkit_tui_engine::AdapterError>>,
) {
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let handler = crate::sessions::Sessions {
        kit: app.kit.clone(),
        workspace: root.into(),
        channel: app.channel.id().clone(),
        policy: app.policy.clone(),
        profiles: app.profiles.clone(),
        services: app.services.clone(),
    };
    let task = tokio::spawn(app.session().run_with_commands(host, handler));
    assert!(matches!(event(&client).await, Event::Snapshot(_)));
    (client, task)
}
async fn finish(client: &Client, id: u64) -> (RunOutcome, Vec<Event>) {
    let mut events = Vec::new();
    loop {
        let next = event(client).await;
        assert!(
            !matches!(&next, Event::Reply { error: Some(_), .. }),
            "{next:?}"
        );
        if let Event::OperationFinished {
            operation, outcome, ..
        } = &next
            && operation.as_str() == format!("operation-{id}")
        {
            return (*outcome, events);
        }
        events.push(next);
    }
}
async fn execute(
    app: &Application,
    root: &std::path::Path,
    argument: &str,
) -> (RunOutcome, Vec<Event>) {
    execute_command(
        app,
        root,
        Command::Invoke {
            name: "mcp".into(),
            arguments: argument.into(),
        },
    )
    .await
}
async fn execute_command(
    app: &Application,
    root: &std::path::Path,
    value: Command,
) -> (RunOutcome, Vec<Event>) {
    let (client, task) = attach(app, root).await;
    command(&client, 81, app.view.room.as_str(), value);
    let result = finish(&client, 81).await;
    drop(client);
    task.await.unwrap().unwrap();
    result
}

fn alive(root: &std::path::Path, id: &str) -> bool {
    running(&std::fs::read_to_string(root.join(format!("{id}.pid"))).unwrap())
}

fn running(pid: &str) -> bool {
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        let listed = std::process::Command::new("tasklist")
            .args(["/NH", "/FI", &filter])
            .output()
            .unwrap();
        return String::from_utf8_lossy(&listed.stdout)
            .split_whitespace()
            .any(|word| word == pid);
    }
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "A scenario told in one piece")]
async fn saving_mcp_connects_and_enables_tools_with_permissions_and_durable_selection() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        ("mcp__demo__read", json!({})),
        ("mcp__demo__read", json!({})),
        ("mcp__demo__danger", json!({})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "normal", "5").await;
    assert!(alive(root.path(), "demo"));
    let sidebar = app.profiles.sidebar(&app.view).await.0;
    let encoded = serde_json::to_string(&sidebar).unwrap();
    assert!(encoded.contains("Connected") && encoded.contains("active tools"));
    assert!(encoded.contains("show:demo"));
    assert!(!encoded.contains("fake_mcp.py"));
    let mut ui = roomkit_tui::Session::default();
    ui.apply(Event::Snapshot(app.session().snapshot().await.unwrap()));
    ui.apply(Event::SidebarChanged {
        conversation: app.view.room.as_str().into(),
        sidebar: Some(sidebar),
    });
    assert!(
        ui.sidebar().is_some(),
        "Application sidebar must satisfy the generic protocol"
    );
    assert!(mock.requests.lock().unwrap().is_empty());
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__demo__read")
    );
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "read")
    );
    assert!(invoke(&app, "delete demo").await.is_err());
    let (client, task) = attach(&app, root.path()).await;
    command(
        &client,
        82,
        "main",
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Use the selected MCP tools".into(),
        },
    );
    let first = approval(&client).await;
    assert!(first.title.contains("mcp__demo__read"));
    assert!(!root.path().join("demo.trace").exists());
    command(
        &client,
        83,
        "main",
        Command::Decide {
            permission: first.id,
            decision: Decision::Deny,
        },
    );
    let second = approval(&client).await;
    assert!(!root.path().join("demo.trace").exists());
    app.policy.set("main", "yolo").unwrap();
    command(
        &client,
        84,
        "main",
        Command::Decide {
            permission: second.id,
            decision: Decision::Allow,
        },
    );
    let (outcome, events) = finish(&client, 82).await;
    assert_eq!(outcome, RunOutcome::Completed);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::PermissionRequested { .. }))
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("demo.trace")).unwrap(),
        "read\ndanger\n"
    );
    let request = mock.requests.lock().unwrap()[0].clone();
    assert!(request.to_string().contains("MCP-SERVER-INSTRUCTIONS"));
    assert!(request.to_string().contains("server_instructions"));
    // The breakdown counts the server's instructions and schemas as sent.
    super::breakdown::fixed_parts_match(&app, &request).await;
    // A server this light stays declared, with nothing to search for.
    let declared = declared(&request);
    assert!(declared.iter().any(|name| name == "mcp__demo__read"));
    assert!(!declared.iter().any(|name| name == "find_tools"));
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    assert!(!alive(root.path(), "demo"));
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(alive(root.path(), "demo"));
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__demo__read")
    );
    invoke(&app, "disable demo").await.unwrap();
    assert!(
        alive(root.path(), "demo"),
        "Disabling exposure does not kill a shared server"
    );
    assert_eq!(
        execute(&app, root.path(), "disconnect demo").await.0,
        RunOutcome::Completed
    );
    assert!(!alive(root.path(), "demo"));
    let encoded = serde_json::to_string(&app.profiles.sidebar(&app.view).await.0).unwrap();
    assert!(encoded.contains("Disconnected") && encoded.contains("0 active tools"));
    app.close().await.unwrap();
    drop(app);
    let reopened = Application::open(&settings, String::new()).await.unwrap();
    assert!(
        !alive(root.path(), "demo"),
        "A manual disconnect survives the restart"
    );
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn legacy_connections_restore_selected_tools_even_when_another_server_fails() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    for id in ["legacy", "unavailable", "disabled"] {
        assert_eq!(
            configure(&app, root.path(), id, "normal", "5").await.0,
            RunOutcome::Completed
        );
    }
    invoke(&app, "toggle:legacy:danger").await.unwrap();
    invoke(&app, "disable disabled").await.unwrap();
    let file = app._storage.database.with_file_name("mcp.json");
    app.close().await.unwrap();
    drop(app);

    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for server in saved["servers"].as_object_mut().unwrap().values_mut() {
        server.as_object_mut().unwrap().remove("reconnect_on_start");
    }
    saved["servers"]["unavailable"]["transport"]["program"] = json!("missing-fixture-executable");
    std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();

    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(alive(root.path(), "legacy"));
    assert!(!alive(root.path(), "disabled"));
    let tools = app.profiles.tools("code").await;
    assert!(tools.iter().any(|t| t.name == "mcp__legacy__read"));
    assert!(!tools.iter().any(|t| t.name == "mcp__legacy__danger"));
    assert!(
        !tools
            .iter()
            .any(|t| t.name.starts_with("mcp__unavailable__"))
    );
    let detail = invoke(&app, "show:unavailable").await.unwrap();
    assert!(format!("{detail:?}").contains("Program not found"));
    app.close().await.unwrap();
}

/// The tools `request` declares to the model, by name.
fn declared(request: &Value) -> Vec<String> {
    request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
        .collect()
}

// The coding slot gives each turn its own application instruction. Follow the
// actual wire requests through that wrapper, including the provider's image role.
#[tokio::test]
async fn a_tool_screenshot_keeps_its_place_across_coding_turns() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![("mcp__demo__read", json!({}))]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    edit_profile(&mut app, "agents", "edit:code", &[("vision", "enabled")]).await;
    configure(&app, root.path(), "demo", "image", "5").await;
    app.policy.set("main", "yolo").unwrap();
    for (operation, prompt) in [
        ("capture", "Read the screenshot."),
        ("follow-right", "What was on the right?"),
        ("follow-left", "And on the left?"),
    ] {
        submit_prompt(&app, operation, prompt).await;
    }
    {
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        let mut previous: &[Value] = &[];
        for request in &requests[1..] {
            let messages = request["messages"].as_array().unwrap();
            assert!(
                messages.starts_with(previous),
                "The previously sent messages changed"
            );
            let images = messages
                .iter()
                .filter_map(|message| message["content"].as_array())
                .flatten()
                .filter(|part| part["type"] == "image_url")
                .count();
            assert_eq!(images, 1);
            previous = messages;
        }
    }
    app.close().await.unwrap();
}

/// Tool Search for a full native profile also keeps a light MCP server available.
#[tokio::test]
async fn compact_tools_reveal_the_guide_and_keep_a_light_server_declared() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        ("find_tools", json!({"query":"docs_read","max_results":1})),
        ("docs_read", json!({"document_id":"project-memory.md"})),
    ])
    .await;
    let mut settings = settings(root.path(), state.path(), &mock.base_url);
    settings.compact_tools = true;
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "long-instructions", "5").await;
    turn(&app).await;
    let requests = mock.requests.lock().unwrap().clone();
    let first = declared(&requests[0]);
    for name in [
        "read",
        "memory",
        "docs_search",
        "edit",
        "shell",
        "find_tools",
        "list_tools",
        "mcp__demo__read",
    ] {
        assert!(first.iter().any(|tool| tool == name), "{name}: {first:?}");
    }
    assert!(!first.iter().any(|tool| tool == "docs_read"));
    let system = requests[0]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains(&"a".repeat(5000)) && !system.contains(&"b".repeat(1000)));
    assert!(system.contains("Consult the RoomKit Code guide — docs_"));
    let second = declared(&requests[1]);
    assert!(second.iter().any(|tool| tool == "docs_read"));
    assert!(!second.iter().any(|tool| tool == "web_fetch"));
    let result = requests[2]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(result["role"], "tool");
    assert!(
        result["content"]
            .as_str()
            .unwrap()
            .contains("1: # Project memory"),
        "{result}"
    );
    super::breakdown::fixed_parts_match(&app, &requests[0]).await;
    app.close().await.unwrap();
}

/// A server whose schemas would fill the window stays out of the requests: the
/// native tools stay declared, the search answers without an approval, and the
/// tool it finds is declared next and asks for its approval as any MCP tool.
#[tokio::test]
async fn heavy_mcp_tools_wait_behind_find_tools_while_native_tools_stay_declared() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        ("find_tools", json!({"query": "read"})),
        ("mcp__heavy__read", json!({})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "heavy", "heavy", "5").await;
    let (client, task) = attach(&app, root.path()).await;
    command(
        &client,
        82,
        "main",
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Use the heavy server".into(),
        },
    );
    let permission = approval(&client).await;
    assert!(permission.title.contains("mcp__heavy__read"));
    command(
        &client,
        83,
        "main",
        Command::Decide {
            permission: permission.id,
            decision: Decision::Allow,
        },
    );
    assert_eq!(finish(&client, 82).await.0, RunOutcome::Completed);
    assert_eq!(
        std::fs::read_to_string(root.path().join("heavy.trace")).unwrap(),
        "read\n"
    );
    let requests = mock.requests.lock().unwrap().clone();
    let prompt = requests[0]["messages"][0]["content"].as_str().unwrap();
    assert!(
        prompt.contains("Current capability inventory (provided by the application for this run)")
    );
    let first = declared(&requests[0]);
    for name in ["read", "shell", "find_tools", "list_tools"] {
        assert!(first.iter().any(|tool| tool == name), "{name}: {first:?}");
    }
    assert!(
        !first.iter().any(|tool| tool.starts_with("mcp__")),
        "{first:?}"
    );
    let found = declared(&requests[1]);
    assert!(
        found.iter().any(|tool| tool == "mcp__heavy__read"),
        "{found:?}"
    );
    assert!(found.iter().any(|tool| tool == "read"), "{found:?}");
    assert!(
        !found.iter().any(|tool| tool == "mcp__heavy__danger"),
        "{found:?}"
    );
    // The breakdown counts what the first request carried, not what it hid.
    super::breakdown::fixed_parts_match(&app, &requests[0]).await;
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}

/// A provider can forward a name it did not receive a schema for. Only a
/// configured tool reaches approval, and only an approved call reaches MCP.
#[tokio::test]
async fn exact_deferred_mcp_names_still_require_a_catalogue_match_and_approval() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        ("mcp__heavy__nonexistent", json!({})),
        ("mcp__heavy__read", json!({})),
    ])
    .await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "heavy", "heavy", "5").await;
    let (client, task) = attach(&app, root.path()).await;
    command(
        &client,
        82,
        "main",
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Read the record".into(),
        },
    );
    let permission = approval(&client).await;
    assert!(permission.title.contains("mcp__heavy__read"));
    let trace = root.path().join("heavy.trace");
    assert!(!trace.exists());
    command(
        &client,
        83,
        "main",
        Command::Decide {
            permission: permission.id,
            decision: Decision::Allow,
        },
    );
    assert_eq!(finish(&client, 82).await.0, RunOutcome::Completed);
    assert_eq!(std::fs::read_to_string(trace).unwrap(), "read\n");
    let requests = mock.requests.lock().unwrap().clone();
    for request in &requests[..2] {
        assert!(
            !declared(request)
                .iter()
                .any(|name| name.starts_with("mcp__heavy__"))
        );
    }
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
}

/// The agent's context capacity counts: a light server waits too when it passes
/// the engine's share of a small window.
#[tokio::test]
async fn a_light_server_waits_behind_find_tools_on_a_small_context_capacity() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let cli = Cli::try_parse_from([
        "roomkit-code",
        root.path().to_str().unwrap(),
        "--state-dir",
        state.path().to_str().unwrap(),
        "--base-url",
        &mock.base_url,
        "--model",
        "fixture-model",
        "--context-window",
        "1000",
        "--session",
        "main",
    ])
    .unwrap();
    let settings = Settings::load(&cli).unwrap();
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "normal", "5").await;
    turn(&app).await;
    let first = declared(&mock.requests.lock().unwrap()[0]);
    assert!(first.iter().any(|tool| tool == "find_tools"), "{first:?}");
    assert!(
        !first.iter().any(|tool| tool.starts_with("mcp__")),
        "{first:?}"
    );
    app.close().await.unwrap();
}

/// An MCP server's tool named like a built-in tool is the server's only
/// under its alias: a call of the built-in tool never reaches the server.
#[tokio::test]
async fn a_built_in_call_never_reaches_an_mcp_tool_of_the_same_name() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("notes.md"), "# Fixture notes").unwrap();
    let mock = Mock::start(vec![("read", json!({"path":"notes.md"}))]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "normal", "5").await;
    // The fixture server lists `read` too, selected under its alias.
    let tools = app.profiles.tools("code").await;
    assert!(tools.iter().any(|t| t.name == "mcp__demo__read"));
    assert!(tools.iter().any(|t| t.name == "read"));
    let session = turn(&app).await;
    let read = session
        .snapshot()
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            Item::Tool { call, .. } if call.name == "read" => Some(call.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(read.state, ToolState::Succeeded, "{}", read.text);
    assert!(read.text.contains("# Fixture notes"), "{}", read.text);
    assert!(
        !root.path().join("demo.trace").exists(),
        "The MCP server received no call"
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn mcp_failed_startup_timeout_and_cancel_do_not_leak_or_leave_processes() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    for (id, mode) in [("failure", "fail"), ("timeout", "hang")] {
        let (outcome, events) = configure(&app, root.path(), id, mode, "1").await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(!format!("{events:?}").contains("FIXTURE-PRIVATE-CREDENTIAL"));
        assert!(!alive(root.path(), id));
    }
    let form = stdio_form(&app, root.path(), "cancel", "hang", "120", false).await;
    let (client, task) = attach(&app, root.path()).await;
    command(&client, 90, "main", form);
    let run = loop {
        if let Event::RunStarted { run, .. } = event(&client).await {
            break run;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.path().join("cancel.pid").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    command(&client, 91, "main", Command::Interrupt { run });
    assert_eq!(finish(&client, 90).await.0, RunOutcome::Interrupted);
    assert!(!alive(root.path(), "cancel"));
    assert!(mock.requests.lock().unwrap().is_empty());
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    let log =
        std::fs::read_to_string(app._storage.database.with_file_name("diagnostics.jsonl")).unwrap();
    assert!(!log.contains("FIXTURE-PRIVATE-CREDENTIAL"));
    assert!(log.contains("mcp_connection"));
}

#[tokio::test]
async fn a_large_catalogue_and_a_second_server_get_their_own_tool_selections() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    let (outcome, _) = configure(&app, root.path(), "catalogue", "large", "5").await;
    assert_eq!(outcome, RunOutcome::Completed);
    configure(&app, root.path(), "dice", "normal", "5").await;
    let tools = app.profiles.tools("code").await;
    assert_eq!(
        tools
            .iter()
            .filter(|t| t.name.starts_with("mcp__catalogue__"))
            .count(),
        75
    );
    assert!(tools.iter().any(|t| t.name == "mcp__dice__read"));
    invoke(&app, "enable catalogue").await.unwrap();
    invoke(&app, "disable catalogue").await.unwrap();
    let CommandResult::Events(events) = invoke(&app, "tools:catalogue:30").await.unwrap() else {
        panic!("Expected tools page")
    };
    let [Event::Panel { panel, .. }] = events.as_slice() else {
        panic!("Opening a page presents a new panel")
    };
    let choice = &panel.actions[20];
    assert_eq!(choice.label, "[off] tool-050");
    assert_eq!(choice.setting.as_ref().unwrap().checked, Some(false));
    let CommandResult::Events(events) = invoke(&app, &choice.value).await.unwrap() else {
        panic!("Expected the selection to update the page")
    };
    let [Event::PanelUpdated { panel: updated, .. }] = events.as_slice() else {
        panic!("Switching a tool must update the open panel in place")
    };
    assert_eq!(updated.id, panel.id);
    assert_eq!(updated.actions[20].value, choice.value);
    assert_eq!(updated.actions[20].label, "[on] tool-050");
    assert_eq!(
        updated.actions[20].setting.as_ref().unwrap().checked,
        Some(true)
    );
    let selected = app
        .profiles
        .tools("code")
        .await
        .into_iter()
        .filter(|t| t.name.starts_with("mcp__catalogue__"))
        .map(|t| t.name)
        .collect::<Vec<_>>();
    assert_eq!(selected, vec!["mcp__catalogue__tool-050"]);
    let provider = saved_provider_id(&settings);
    edit_profile(
        &mut app,
        "agents",
        "add",
        &[
            ("id", "reviewer"),
            ("label", "Reviewer"),
            ("provider", &provider),
            ("model", "fixture-model"),
            ("tools", ""),
        ],
    )
    .await;
    assert!(
        !app.profiles
            .tools("reviewer")
            .await
            .iter()
            .any(|t| t.name.starts_with("mcp__"))
    );
    app.close().await.unwrap();
    assert!(!alive(root.path(), "catalogue"));
}

#[tokio::test]
async fn interrupting_an_mcp_tool_notifies_server_without_closing_the_shared_connection() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![("mcp__demo__slow", json!({}))]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "normal", "5").await;
    app.policy.set("main", "yolo").unwrap();
    let (client, task) = attach(&app, root.path()).await;
    command(
        &client,
        92,
        "main",
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Call the slow fixture".into(),
        },
    );
    let run = loop {
        if let Event::RunStarted { run, .. } = event(&client).await {
            break run;
        }
    };
    let trace = root.path().join("demo.trace");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !trace.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    command(&client, 93, "main", Command::Interrupt { run });
    assert_eq!(finish(&client, 92).await.0, RunOutcome::Interrupted);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !std::fs::read_to_string(&trace)
            .unwrap()
            .contains("cancelled")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(alive(root.path(), "demo"));
    drop(client);
    task.await.unwrap().unwrap();
    app.close().await.unwrap();
    assert!(!alive(root.path(), "demo"));
}

#[tokio::test]
async fn application_exit_joins_a_pending_mcp_connection_after_view_detach() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let form = stdio_form(&app, root.path(), "pending", "hang", "120", false).await;
    let (client, task) = attach(&app, root.path()).await;
    command(&client, 94, "main", form);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.path().join("pending.pid").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    drop(client);
    task.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(5), app.close())
        .await
        .unwrap()
        .unwrap();
    assert!(!alive(root.path(), "pending"));
}

struct HttpFixture {
    child: std::process::Child,
    url: String,
}
impl HttpFixture {
    async fn start(root: &std::path::Path) -> Self {
        let script = root.join("mcp_http.py");
        std::fs::write(&script, include_str!("mcp_http_server.py")).unwrap();
        let port = root.join("http.port");
        let errors = root.join("http.stderr");
        let child = std::process::Command::new("python3")
            .arg(script)
            .arg(&port)
            .arg(root.join("http.trace"))
            .arg("PATH")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::fs::File::create(&errors).unwrap())
            .spawn()
            .unwrap();
        let mut fixture = Self {
            child,
            url: String::new(),
        };
        fixture.wait_ready(&port, &errors).await;
        fixture.url = format!(
            "http://127.0.0.1:{}/mcp",
            std::fs::read_to_string(port).unwrap()
        );
        fixture
    }

    async fn wait_ready(&mut self, port: &std::path::Path, errors: &std::path::Path) {
        let ready = tokio::time::timeout(Duration::from_secs(5), async {
            while !port.exists() {
                if let Some(status) = self.child.try_wait().unwrap() {
                    panic!(
                        "HTTP fixture exited with {status}: {}",
                        std::fs::read_to_string(errors).unwrap()
                    );
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            ready.is_ok(),
            "HTTP fixture did not start: {}",
            std::fs::read_to_string(errors).unwrap()
        );
    }
}
impl Drop for HttpFixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
async fn configure_http(app: &Application, root: &std::path::Path, action: &str, url: &str) {
    assert_eq!(
        submit_http(app, root, action, url).await,
        RunOutcome::Completed
    );
}

/// Opens the HTTP form with `action`, submits it for `url` and tells how
/// the connection it starts ended.
async fn submit_http(
    app: &Application,
    root: &std::path::Path,
    action: &str,
    url: &str,
) -> RunOutcome {
    let CommandResult::Events(events) = invoke(app, action).await.unwrap() else {
        panic!("Expected HTTP form")
    };
    let Event::Form { form, .. } = &events[0] else {
        panic!("Expected HTTP form")
    };
    assert!(form.title.contains("HTTP"));
    let values = [
        ("label", "remote"),
        ("auth", "bearer"),
        ("url", url),
        ("bearer_env", "PATH"),
        // As typed, with the space a paste leaves.
        ("timeout", "5 "),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect::<FormValues>();
    let command = Command::SubmitForm {
        name: "mcp".into(),
        form: form.id.clone(),
        values: Box::new(values),
    };
    execute_command(app, root, command).await.0
}

/// Review finding: when a reconnection failed and the previous connection
/// was kept, the attempt was taken for a success: the diagnostics recorded
/// "Connected" and the tools' activation went on.
#[tokio::test]
async fn a_failed_http_reconnection_keeps_the_previous_connection_and_is_a_failure() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let fixture = HttpFixture::start(root.path()).await;
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure_http(&app, root.path(), "add-http", &fixture.url).await;
    // Nothing listens on the discard port.
    let outcome = submit_http(&app, root.path(), "edit remote", "http://127.0.0.1:9/mcp").await;
    assert_eq!(outcome, RunOutcome::Failed);
    // The session that answered is neither closed nor replaced.
    assert!(!root.path().join("http.trace").exists());
    let tools = app.profiles.tools("code").await;
    assert!(tools.iter().any(|t| t.name == "mcp__remote__read"));
    let log =
        std::fs::read_to_string(app._storage.database.with_file_name("diagnostics.jsonl")).unwrap();
    let attempts: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("\"mcp_connection\""))
        .collect();
    assert_eq!(attempts.len(), 2, "{log}");
    assert!(attempts[0].contains("\"status\":\"Connected\""), "{log}");
    assert!(attempts[1].contains("previous connection kept"), "{log}");
    app.close().await.unwrap();
}

#[tokio::test]
async fn http_mcp_uses_saved_references_permissions_and_closes_the_session() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let fixture = HttpFixture::start(root.path()).await;
    let mock = Mock::start(vec![("mcp__remote__read", json!({}))]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure_http(&app, root.path(), "add-http", &fixture.url).await;
    assert!(!root.path().join("http.trace").exists());
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__remote__read")
    );
    let (client, task) = attach(&app, root.path()).await;
    command(
        &client,
        91,
        "main",
        Command::Submit {
            agent: app.view.agent.as_str().into(),
            text: "Use remote read".into(),
        },
    );
    let permission = approval(&client).await;
    assert!(permission.title.contains("mcp__remote__read"));
    assert!(!root.path().join("http.trace").exists());
    command(
        &client,
        92,
        "main",
        Command::Decide {
            permission: permission.id,
            decision: Decision::Allow,
        },
    );
    assert_eq!(finish(&client, 91).await.0, RunOutcome::Completed);
    assert_eq!(
        std::fs::read_to_string(root.path().join("http.trace")).unwrap(),
        "read\n"
    );
    drop(client);
    task.await.unwrap().unwrap();
    configure_http(&app, root.path(), "edit remote", &fixture.url).await;
    assert_eq!(
        std::fs::read_to_string(root.path().join("http.trace")).unwrap(),
        "read\ndelete\n"
    );
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__remote__read")
    );
    app.close().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(root.path().join("http.trace")).unwrap(),
        "read\ndelete\ndelete\n"
    );
    drop(app);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__remote__read")
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn editing_a_live_mcp_server_reconnects_and_preserves_custom_or_disabled_tools() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(
        configure(&app, root.path(), "demo", "normal", "5").await.0,
        RunOutcome::Completed
    );
    invoke(&app, "toggle:demo:danger").await.unwrap();
    let previous = std::fs::read_to_string(root.path().join("demo.pid")).unwrap();
    let edit = stdio_form(&app, root.path(), "demo", "normal", "5", true).await;
    assert!(
        alive(root.path(), "demo"),
        "Opening an editor must keep the connection alive"
    );
    assert_eq!(
        execute_command(&app, root.path(), edit).await.0,
        RunOutcome::Completed
    );
    assert_ne!(
        previous,
        std::fs::read_to_string(root.path().join("demo.pid")).unwrap()
    );
    assert!(!running(&previous));
    let selected = app.profiles.tools("code").await;
    assert!(selected.iter().any(|t| t.name == "mcp__demo__read"));
    assert!(!selected.iter().any(|t| t.name == "mcp__demo__danger"));
    // A failed replacement is saved for correction, closes the old process,
    // and withdraws unavailable tools from the active agent.
    let edit = stdio_form(&app, root.path(), "demo", "fail", "5", true).await;
    assert_eq!(
        execute_command(&app, root.path(), edit).await.0,
        RunOutcome::Failed
    );
    assert!(!alive(root.path(), "demo"));
    assert!(
        !app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name.starts_with("mcp__"))
    );
    let edit = stdio_form(&app, root.path(), "demo", "normal", "5", true).await;
    assert_eq!(
        execute_command(&app, root.path(), edit).await.0,
        RunOutcome::Completed
    );
    assert!(
        !app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__demo__danger")
    );
    invoke(&app, "disable demo").await.unwrap();
    let edit = stdio_form(&app, root.path(), "demo", "normal", "5", true).await;
    assert_eq!(
        execute_command(&app, root.path(), edit).await.0,
        RunOutcome::Completed
    );
    assert!(
        !app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name.starts_with("mcp__"))
    );
    assert!(alive(root.path(), "demo"));
    assert!(mock.requests.lock().unwrap().is_empty());
    app.close().await.unwrap();
}

#[tokio::test]
async fn invalid_mcp_edits_keep_the_saved_configuration_and_live_connection() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    configure(&app, root.path(), "demo", "normal", "5").await;
    let file = app._storage.database.with_file_name("mcp.json");
    let before = std::fs::read(&file).unwrap();
    let pid = std::fs::read_to_string(root.path().join("demo.pid")).unwrap();
    let mut edit = stdio_form(&app, root.path(), "demo", "normal", "5", true).await;
    let Command::SubmitForm { values, .. } = &mut edit else {
        panic!("Expected form")
    };
    values.insert(
        "environment",
        "API_KEY=${ROOMKIT_MCP_AUTOCONNECT_MISSING_KEY}",
    );
    let error = app
        .profiles
        .mcp(&app.kit, request(&app, edit), app.view.clone())
        .await
        .unwrap_err();
    assert!(error.contains("missing"));
    assert_eq!(before, std::fs::read(&file).unwrap());
    assert_eq!(
        pid,
        std::fs::read_to_string(root.path().join("demo.pid")).unwrap()
    );
    assert!(alive(root.path(), "demo"));
    invoke(&app, "close").await.unwrap();
    assert!(alive(root.path(), "demo"));
    assert!(
        app.profiles
            .tools("code")
            .await
            .iter()
            .any(|t| t.name == "mcp__demo__read")
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn memory_reads_the_selected_server_and_plan_refuses_writes_before_transport() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![
        ("memory", json!({"action":"read","id":"ci"})),
        (
            "memory",
            json!({"action":"save","id":"ci","title":"No","text":"forbidden","revision":"r1"}),
        ),
    ])
    .await;
    let mut settings = settings(project.path(), state.path(), &mock.base_url);
    settings.mode = crate::permissions::Mode::Plan;
    settings.memory = toml::from_str("backend='mcp'\nserver='notes'").unwrap();
    let app = Application::open(&settings, String::new()).await.unwrap();
    let (finished, _) = configure(&app, project.path(), "notes", "memory", "10").await;
    assert_eq!(finished, RunOutcome::Completed);
    turn(&app).await;
    let trace = std::fs::read_to_string(project.path().join("notes.trace")).unwrap();
    assert!(trace.lines().any(|line| line == "search"), "{trace}");
    assert!(trace.lines().any(|line| line == "read"), "{trace}");
    assert!(!trace.lines().any(|line| line == "save"), "{trace}");
    let wire = mock.requests.lock().unwrap().clone();
    assert!(wire[0]["messages"].to_string().contains("CI runner"));
    assert!(
        wire[1]["messages"]
            .to_string()
            .contains("blue remote runner")
    );
    assert!(!wire[0]["tools"].to_string().contains("mcp__notes__memory"));
    app.close().await.unwrap();
}
