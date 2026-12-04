use super::*;
use crate::names::{COMPUTER_INSPECT_WINDOW as INSPECT, COMPUTER_LIST_WINDOWS as LIST};
use roomkit_tui::protocol::{Decision, QuestionAnswer};

// Exercise the picker and the subsequent approval through the same events both views use.
#[tokio::test]
async fn choosing_a_machine_approves_one_call_and_names_the_next_observation() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let trace = state.path().join("calls");
    let document = state.path().join("machines.json");
    let args = json!([
        "-c",
        include_str!("mcp_server.py"),
        "desktop",
        state.path().join("pid"),
        trace
    ]);
    crate::storage::document::Document::<Value>::load(document).unwrap().save(json!({
        "first":{"backend":"cua_launcher","label":"Unused desktop","command":"/bin/false","args":[]},
        "second":{"backend":"cua_launcher","label":"Ubuntu demo","command":"python3","args":args}
    })).unwrap();
    let mock = Mock::start(vec![
        (LIST, json!({})),
        (INSPECT, json!({"window_id":"12:34"})),
    ])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    edit_profile(
        &mut app,
        "agents",
        "edit:code",
        &[("tools", &format!("{LIST},{INSPECT}"))],
    )
    .await;
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let serving = tokio::spawn(app.session().run(host));
    event(&client).await;
    command(
        &client,
        1,
        "main",
        Command::Submit {
            agent: "code".into(),
            text: "Observe the test desktop".into(),
        },
    );
    let question = loop {
        match event(&client).await {
            Event::QuestionAsked { question, .. } => break question,
            Event::PermissionRequested { .. } => {
                panic!("The desktop choice approves this observation")
            }
            other => assert!(
                !matches!(other, Event::OperationFinished { .. }),
                "{other:?}"
            ),
        }
    };
    assert!(!trace.exists());
    let picked = question.items[0]
        .options
        .iter()
        .find(|o| o.label.ends_with("Ubuntu demo"))
        .unwrap();
    command(
        &client,
        2,
        "main",
        Command::AnswerQuestion {
            question: question.id,
            answers: Some(vec![QuestionAnswer::new(vec![picked.label.clone()])]),
        },
    );
    let card = approval(&client).await;
    assert!(
        card.title.contains(INSPECT) && card.title.contains("Ubuntu demo"),
        "{}",
        card.title
    );
    assert_eq!(std::fs::read_to_string(&trace).unwrap(), "list_windows\n");
    command(
        &client,
        3,
        "main",
        Command::Decide {
            permission: card.id,
            decision: Decision::Deny,
        },
    );
    loop {
        if matches!(event(&client).await, Event::OperationFinished { .. }) {
            break;
        }
    }
    assert_eq!(std::fs::read_to_string(trace).unwrap(), "list_windows\n");
    drop(client);
    serving.await.unwrap().unwrap();
    app.close().await.unwrap();
}

#[tokio::test]
async fn a_one_off_machine_form_can_be_corrected_and_grants_only_its_agent_access() {
    use roomkit_tui::protocol::FormValues;
    use roomkit_tui_engine::CommandResult;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let app = Application::open(
        &settings(project.path(), state.path(), &mock.base_url),
        String::new(),
    )
    .await
    .unwrap();
    let machines = &app.profiles.resources.computer;
    let invoke = |action: &str| {
        Request::new(
            RequestId::new(1),
            "machines",
            app.view.room.as_str(),
            Command::Invoke {
                name: "machines".into(),
                arguments: action.into(),
            },
        )
    };
    let CommandResult::Events(events) = machines.panel(&app.view, invoke("add")).await.unwrap()
    else {
        panic!("Expected form")
    };
    let Event::Form { form, .. } = &events[0] else {
        panic!("Expected form")
    };
    let submit = |id: &str, space: &str| {
        let mut values = FormValues::default();
        values.insert("space", space);
        values.insert("label", "One-off Ubuntu");
        values.insert("remember", "once");
        Request::new(
            RequestId::new(2),
            "machines",
            app.view.room.as_str(),
            Command::SubmitForm {
                name: "machines".into(),
                form: id.into(),
                values: Box::new(values),
            },
        )
    };
    assert!(
        machines
            .panel(&app.view, submit("stale-form", "ubuntu"))
            .await
            .is_err()
    );
    assert!(
        machines
            .panel(&app.view, submit(&form.id, "-invalid"))
            .await
            .is_err()
    );
    let CommandResult::Events(events) = machines
        .panel(&app.view, submit(&form.id, "local:ubuntu"))
        .await
        .unwrap()
    else {
        panic!("Expected directory")
    };
    let Event::Choices { choices, .. } = &events[0] else {
        panic!("Expected directory")
    };
    assert!(choices.iter().any(|c| c.label == "One-off Ubuntu"));
    assert!(choices.iter().any(|c| c.value == "disconnect"));
    assert!(
        machines
            .panel(&app.view, submit(&form.id, "other"))
            .await
            .is_err()
    );
    assert!(!state.path().join("machines.json").exists());
    let mut other = app.view.clone();
    other.agent = ChannelId::new("other").unwrap();
    let CommandResult::Events(events) = machines.panel(&other, invoke("list")).await.unwrap()
    else {
        panic!("Expected directory")
    };
    let Event::Choices { choices, .. } = &events[0] else {
        panic!("Expected directory")
    };
    assert!(
        !choices
            .iter()
            .any(|c| c.label == "One-off Ubuntu" || c.value == "disconnect")
    );
    app.close().await.unwrap();
}
