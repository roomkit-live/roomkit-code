//! A connection edit reaches every agent assembled on it, not only the one
//! the view shows.
use super::*;
use roomkit_tui_engine::CommandResult;

#[tokio::test]
async fn a_rotated_key_reaches_an_agent_that_is_not_selected() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let first = Mock::with_answer(vec![], "First agent answer").await;
    let second = Mock::with_answer(vec![], "Second agent answer").await;
    let settings = settings(root.path(), state.path(), &first.base_url);
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    add_connection(
        &app,
        &[
            ("id", "secondary"),
            ("label", "Second connection"),
            ("url", &second.base_url),
            ("auth", "stored"),
            ("key", "first-key"),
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
        ],
    )
    .await;
    turn_operation(&app, "before-rotation").await;
    assert_eq!(
        second.headers.lock().unwrap().as_slice(),
        ["Bearer first-key"]
    );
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
    // The key changes while another agent is the one shown; pasted, it
    // comes with the line break of the console it was copied from.
    edit_profile(
        &mut app,
        "providers",
        "edit:secondary",
        &[("key", "rotated-key\n")],
    )
    .await;
    assert_eq!(app.view.agent.as_str(), "code");
    // The reviewer's next turn, which nothing assembles anew on the way.
    app.view.agent = roomkit::model::ChannelId::new("reviewer").unwrap();
    turn_operation(&app, "after-rotation").await;
    assert_eq!(
        second.headers.lock().unwrap().last().unwrap(),
        "Bearer rotated-key"
    );
    app.close().await.unwrap();
}

/// An application whose view shows `reviewer`, an agent on the connection
/// `secondary` at `address`.
async fn with_a_reviewer(settings: &Settings, address: &str) -> Application {
    let mut app = Application::open(settings, String::new()).await.unwrap();
    let connection = [
        ("id", "secondary"),
        ("label", "Second connection"),
        ("url", address),
    ];
    add_connection(&app, &connection).await;
    let reviewer = [
        ("id", "reviewer"),
        ("label", "Reviewer"),
        ("provider", "secondary"),
        ("model", "second-model"),
        ("context", "32768"),
    ];
    edit_profile(&mut app, "agents", "add", &reviewer).await;
    app
}

/// Changes the stored connections as another instance would, then opens a
/// profile menu in this one, which reads them again.
async fn another_instance_wrote(
    app: &Application,
    state: &std::path::Path,
    change: impl FnOnce(&mut Value),
) {
    let stored = state.join("connections.json");
    let mut connections: Value = serde_json::from_slice(&std::fs::read(&stored).unwrap()).unwrap();
    change(&mut connections["profiles"]);
    std::fs::write(&stored, connections.to_string()).unwrap();
    let opened = Command::Invoke {
        name: "providers".into(),
        arguments: String::new(),
    };
    profile_command(app, opened).await.unwrap();
}

/// What another instance wrote reaches this one's agents once it reads the
/// files again, as it does to open a menu: the agent then asks the address
/// the menu shows.
#[tokio::test]
async fn a_change_another_instance_wrote_reaches_this_one_s_agent() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let first = Mock::start(vec![]).await;
    let (old, new) = (Mock::start(vec![]).await, Mock::start(vec![]).await);
    let settings = settings(root.path(), state.path(), &first.base_url);
    let app = with_a_reviewer(&settings, &old.base_url).await;
    turn_operation(&app, "before").await;
    let asked = |mock: &Mock| mock.requests.lock().unwrap().len();
    assert_eq!((asked(&old), asked(&new)), (1, 0));
    another_instance_wrote(&app, state.path(), |connections| {
        let address = &mut connections["secondary"]["base_url"];
        assert_eq!(*address, json!(old.base_url), "{address}");
        *address = json!(new.base_url);
    })
    .await;
    turn_operation(&app, "after").await;
    assert_eq!((asked(&old), asked(&new)), (1, 1));
    app.close().await.unwrap();
}

/// Opening a menu takes no agent away: one that cannot be assembled on
/// what another instance wrote, its connection gone, goes on as it was
/// assembled.
#[tokio::test]
async fn an_agent_another_instance_left_unassemblable_goes_on_as_assembled() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let first = Mock::start(vec![]).await;
    let old = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &first.base_url);
    let app = with_a_reviewer(&settings, &old.base_url).await;
    another_instance_wrote(&app, state.path(), |connections| {
        connections.as_object_mut().unwrap().remove("secondary");
    })
    .await;
    assert!(!app.profiles.tools("reviewer").await.is_empty());
    turn_operation(&app, "after").await;
    assert_eq!(old.requests.lock().unwrap().len(), 1);
    app.close().await.unwrap();
}
