use super::*;
use crate::names::{
    COMPUTER_ACT as ACT, COMPUTER_INSPECT_WINDOW as INSPECT, COMPUTER_LIST_WINDOWS as LIST,
};
use roomkit_tui::protocol::{Decision, QuestionAnswer};

fn save_desktop_fixture(state: &std::path::Path) -> std::path::PathBuf {
    let trace = state.join("calls");
    let document = state.join("machines.json");
    let args = json!([
        "-c",
        include_str!("mcp_server.py"),
        "desktop",
        state.join("pid"),
        trace
    ]);
    crate::storage::document::Document::<Value>::load(document).unwrap().save(json!({
        "first":{"backend":"cua_launcher","label":"Unused desktop","command":"/bin/false","args":[]},
        "second":{"backend":"cua_launcher","label":"Ubuntu demo","command":"python3","args":args}
    })).unwrap();
    trace
}

async fn select_from_picker(client: &roomkit_tui::Client, label: &str) {
    let question = loop {
        match event(client).await {
            Event::QuestionAsked { question, .. } => break question,
            Event::PermissionRequested { .. } => {
                panic!("The desktop must be chosen first")
            }
            other => assert!(
                !matches!(other, Event::OperationFinished { .. }),
                "{other:?}"
            ),
        }
    };
    let picked = question.items[0]
        .options
        .iter()
        .find(|o| o.label.ends_with(label))
        .unwrap();
    command(
        client,
        2,
        "main",
        Command::AnswerQuestion {
            question: question.id,
            answers: Some(vec![QuestionAnswer::new(vec![picked.label.clone()])]),
        },
    );
}

// Exercise the picker and the subsequent approval through the same events both views use.
#[tokio::test]
async fn choosing_a_machine_requires_separate_approval_for_the_first_observation() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let trace = save_desktop_fixture(state.path());
    let key = json!({"window_id":"12:34", "delivery_mode":"foreground", "observe":"tree", "action":{"type":"press_key","key":"7"}});
    let long_text = "sample text ".repeat(200);
    let mock = Mock::start(vec![
        (
            ACT,
            json!({"window_id":"12:34", "action":{"type":"type_text", "text":long_text}}),
        ),
        (LIST, json!({})),
        (ACT, key.clone()),
        (INSPECT, json!({"window_id":"12:34"})),
        (ACT, key),
    ])
    .await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    edit_profile(
        &mut app,
        "agents",
        "edit:code",
        &[("tools", &format!("{LIST},{INSPECT},{ACT}"))],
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
    select_from_picker(&client, "Ubuntu demo").await;
    let decide = |seq, permission, decision| {
        command(
            &client,
            seq,
            "main",
            Command::Decide {
                permission,
                decision,
            },
        )
    };
    let first = approval(&client).await;
    assert!(first.title.contains(ACT) && first.detail.contains(&long_text));
    assert!(!trace.exists());
    decide(3, first.id, Decision::Allow);
    // An unobserved window still cannot receive input.
    let list = approval(&client).await;
    assert!(list.title.contains(LIST) && list.title.contains("Ubuntu demo"));
    assert!(!trace.exists());
    decide(4, list.id, Decision::Allow);
    let action = approval(&client).await;
    assert!(action.title.contains(ACT) && action.title.contains("Ubuntu demo"));
    assert!(action.title.contains("foreground") && action.title.contains("window tree"));
    assert!(action.detail.contains("press_key") && action.detail.contains("12:34"));
    assert_eq!(std::fs::read_to_string(&trace).unwrap(), "list_windows\n");
    decide(5, action.id, Decision::Allow);
    let inspect = approval(&client).await;
    {
        let requests = mock.requests.lock().unwrap();
        let old_list = |index: usize| {
            requests[index]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["tool_call_id"] == "call-1")
                .unwrap()["content"]
                .to_string()
        };
        assert!(old_list(2).contains("Notes"));
        assert!(old_list(3).contains("[stale_tool_result]"));
        assert!(!old_list(3).contains("Notes"));
    }
    assert!(inspect.title.contains(INSPECT) && inspect.title.contains("Ubuntu demo"));
    decide(6, inspect.id, Decision::Deny);
    let pending = approval(&client).await;
    app.policy.set("main", "plan").unwrap();
    decide(7, pending.id, Decision::Allow);
    loop {
        if matches!(event(&client).await, Event::OperationFinished { .. }) {
            break;
        }
    }
    assert_eq!(
        std::fs::read_to_string(trace).unwrap(),
        "list_windows\npress_key\nget_window_state\n"
    );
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
