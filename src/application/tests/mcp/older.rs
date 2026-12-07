//! A stdio server whose SDK stops on the methods it does not know.
use super::*;

#[tokio::test]
async fn a_server_that_stops_on_the_discovery_is_connected_by_the_handshake_alone() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let discoveries = || {
        let trace = std::fs::read_to_string(root.path().join("music.trace")).unwrap();
        trace.matches("discover").count()
    };
    let connected = async |app: &Application| {
        let tools = app.profiles.tools("code").await;
        tools.iter().any(|t| t.name == "mcp__music__read")
    };

    let add = stdio_form(&app, root.path(), "music", "old", "5", false).await;
    let (outcome, events) = execute_command(&app, root.path(), add).await;
    assert_eq!(outcome, RunOutcome::Completed, "{events:?}");
    assert!(connected(&app).await);
    assert_eq!(discoveries(), 1);
    app.close().await.unwrap();
    drop(app);

    // The discovery can take ten seconds to fail: a restart does without it.
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(connected(&app).await);
    assert_eq!(discoveries(), 1);
    app.close().await.unwrap();
    drop(app);

    // What was remembered does not lock out an updated server.
    std::fs::write(root.path().join("music.updated"), "").unwrap();
    let app = Application::open(&settings, String::new()).await.unwrap();
    assert!(connected(&app).await);
    assert_eq!(discoveries(), 2);
    app.close().await.unwrap();
}
