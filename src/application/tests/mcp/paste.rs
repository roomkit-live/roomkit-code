//! A server added by pasting the JSON its setup guide publishes.
use super::*;
use roomkit_tui::protocol::{FieldKind, FormSpec};

async fn opened(app: &Application, arguments: &str) -> FormSpec {
    form(invoke(app, arguments).await)
}

fn form(result: std::result::Result<CommandResult, String>) -> FormSpec {
    let CommandResult::Events(mut events) = result.unwrap() else {
        panic!("Expected a form")
    };
    let Event::Form { form, .. } = events.remove(0) else {
        panic!("Expected a form")
    };
    form
}

/// `form` as a view submits it: the values it shows, then `entered`.
fn submission(form: &FormSpec, entered: &[(&str, &str)]) -> Command {
    let mut values: FormValues = form.fields.iter().map(|f| (&f.name, &f.value)).collect();
    for (name, value) in entered {
        values.insert(*name, *value);
    }
    Command::SubmitForm {
        name: "mcp".into(),
        form: form.id.clone(),
        values: Box::new(values),
    }
}

async fn submit(app: &Application, command: Command) -> std::result::Result<CommandResult, String> {
    app.profiles
        .mcp(&app.kit, request(app, command), app.view.clone())
        .await
}

/// What the server started for `id` found in its environment.
fn received(root: &std::path::Path, id: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root.join(format!("{id}.env"))).unwrap()).unwrap()
}

#[tokio::test]
async fn a_pasted_configuration_asks_only_for_its_missing_values_then_connects() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let script = root.path().join("music-mcp.py");
    std::fs::write(&script, include_str!("../mcp_server.py")).unwrap();
    let guide = serde_json::to_string_pretty(&json!({
        "command": "python3",
        "args": [script, "normal", root.path().join("music.pid"), root.path().join("music.trace")],
        "env": {
            "FIXTURE_CLIENT_ID": "<your client id>",
            "FIXTURE_CLIENT_SECRET": "<your secret>",
            "FIXTURE_REDIRECT_URI": "http://127.0.0.1:8080/callback"
        }
    }))
    .unwrap();

    let add = opened(&app, "add").await;
    let review = form(submit(&app, submission(&add, &[("command", &guide)])).await);
    assert!(
        !root.path().join("music.pid").exists(),
        "Nothing starts yet"
    );
    let shown: Vec<_> = review
        .fields
        .iter()
        .map(|f| (f.label.as_str(), f.value.as_str()))
        .collect();
    assert_eq!(shown[0], ("Server name", "music-mcp"));
    assert_eq!(shown[1], ("Program", "python3"));
    assert_eq!(
        shown[3..6],
        [
            ("FIXTURE_CLIENT_ID · to fill in", ""),
            ("FIXTURE_CLIENT_SECRET · to fill in", ""),
            ("FIXTURE_REDIRECT_URI", "http://127.0.0.1:8080/callback"),
        ]
    );
    assert!(review.fields[3].help.contains("<your client id>"));
    assert!(review.fields[4].kind == FieldKind::Secret);

    // One value is still missing: the form stays open and names it.
    let partial = [("environment-0", "fixture-client")];
    let error = submit(&app, submission(&review, &partial)).await.err();
    assert!(error.unwrap().contains("FIXTURE_CLIENT_SECRET"));

    let entered = [partial[0], ("environment-1", "fixture-secret-value")];
    let (outcome, events) = execute_command(&app, root.path(), submission(&review, &entered)).await;
    assert_eq!(outcome, RunOutcome::Completed);
    let expected = json!({
        "FIXTURE_CLIENT_ID": "fixture-client",
        "FIXTURE_CLIENT_SECRET": "fixture-secret-value",
        "FIXTURE_REDIRECT_URI": "http://127.0.0.1:8080/callback"
    });
    assert_eq!(received(root.path(), "music"), expected);
    let tools = app.profiles.tools("code").await;
    assert!(tools.iter().any(|t| t.name == "mcp__music-mcp__read"));

    // Neither the connection, the panel nor the editor repeats the secret.
    let panel = format!("{:?}", invoke(&app, "show:music-mcp").await.unwrap());
    assert!(panel.contains("FIXTURE_CLIENT_SECRET") && panel.contains("Saved privately"));
    let basic = opened(&app, "edit music-mcp").await;
    let advanced = form(submit(&app, submission(&basic, &[("next", "advanced")])).await);
    for text in [
        serde_json::to_string(&events).unwrap(),
        panel,
        serde_json::to_string(&advanced).unwrap(),
    ] {
        assert!(!text.contains("fixture-secret-value"), "{text}");
    }

    // Pasted again, the configuration keeps them too, but it may be another
    // service's: they are shown as kept before anything receives them.
    std::fs::remove_file(root.path().join("music.env")).unwrap();
    let basic = opened(&app, "edit music-mcp").await;
    let advanced = form(submit(&app, submission(&basic, &[("command", &guide)])).await);
    assert!(advanced.title.contains("check the values kept"));
    assert!(
        advanced
            .fields
            .iter()
            .any(|f| f.label == "FIXTURE_CLIENT_SECRET · saved")
    );
    assert!(!root.path().join("music.env").exists());

    // Saved as it is shown, the server keeps its masked values; they also
    // outlive the application.
    let (outcome, _) = execute_command(&app, root.path(), submission(&advanced, &[])).await;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(received(root.path(), "music"), expected);
    app.close().await.unwrap();
    drop(app);
    std::fs::remove_file(root.path().join("music.env")).unwrap();
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert_eq!(received(root.path(), "music"), expected);
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_complete_remote_configuration_connects_from_either_form() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let fixture = HttpFixture::start(root.path()).await;
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    for (action, field, name, token) in [
        ("add", "command", "saved", std::env::var("PATH").unwrap()),
        ("add-http", "url", "referenced", "${PATH}".into()),
    ] {
        let guide = json!({"mcpServers": {name: {
            "url": fixture.url,
            "headers": {"Authorization": format!("Bearer {token}")}
        }}});
        let add = opened(&app, action).await;
        let command = submission(&add, &[(field, &guide.to_string())]);
        let (outcome, _) = execute_command(&app, root.path(), command).await;
        assert_eq!(outcome, RunOutcome::Completed);
        let tools = app.profiles.tools("code").await;
        let tool = format!("mcp__{name}__read");
        assert!(tools.iter().any(|t| t.name == tool), "{tool}");
        let panel = format!("{:?}", invoke(&app, &format!("show:{name}")).await.unwrap());
        assert!(!panel.contains("Authentication: None"), "{panel}");
    }
    app.close().await.unwrap();
}
