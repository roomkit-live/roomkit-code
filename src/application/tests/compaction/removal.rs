//! A fresh room with a reused name must start with a fresh model context.
use super::*;
use roomkit_tui::{
    SessionObserver,
    protocol::{Actor, Snapshot},
};

fn removal(app: &Application, workspace: &std::path::Path) -> crate::HistoryRemoval {
    let observer = SessionObserver::default();
    let mut view = Session::default().with_observer(observer.clone());
    view.apply(Event::Snapshot(Snapshot::new(
        "other",
        "Other",
        Actor::new("code", "Code"),
    )));
    crate::desktop::history_removal(app, workspace, observer)
}

async fn result(ticket: crate::RemovalTicket) -> std::result::Result<(), String> {
    let (confirm, reply) = ticket;
    confirm();
    tokio::task::spawn_blocking(move || reply.recv_timeout(Duration::from_secs(10)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_failed_cleanup_leaves_the_conversation_available_for_retry() {
    let (project, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mock = Mock::start(vec![]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let room = &app.view.room;
    let attachments = crate::storage::project_directory(&settings.state_dir, &settings.workspace)
        .join("attachments");
    std::fs::create_dir_all(&attachments).unwrap();
    let invalid_directory = attachments.join(crate::digest::sha256_hex(room.as_str()));
    std::fs::write(&invalid_directory, b"keep").unwrap();

    let remove = removal(&app, project.path());
    assert!(
        result(remove(room.as_str()))
            .await
            .unwrap_err()
            .contains("attachments")
    );
    assert!(app.kit.store().get_room(room).await.unwrap().is_some());
    assert_eq!(std::fs::read(&invalid_directory).unwrap(), b"keep");
    std::fs::remove_file(invalid_directory).unwrap();
    result(remove(room.as_str())).await.unwrap();
    assert!(app.kit.store().get_room(room).await.unwrap().is_none());
    app.close().await.unwrap();
}

#[tokio::test]
async fn deleting_a_compacted_room_clears_the_next_model_request() {
    let (root, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mock = Mock::start(vec![]).await;
    let (app, settings) = three_turns(root.path(), state.path(), &mock).await;
    let compactions = &app.profiles.resources.compactions;
    let room = app.view.room.as_str();
    let remove = removal(&app, root.path());
    let held = mock.summaries_held.lock().await;
    handler(&app, &settings)
        .handle(invoke(&app, "compact"), app.view.clone())
        .await
        .unwrap();
    until("summary request", || {
        summaries(&mock.requests.lock().unwrap()) == 1
    })
    .await;
    assert!(
        result(remove(room))
            .await
            .unwrap_err()
            .contains("still working")
    );
    drop(held);
    until("saved summary", || !compactions.compacting(room)).await;
    assert_eq!(compactions.get(room, "code").unwrap().summary, SUMMARY);
    result(remove(room)).await.unwrap();
    assert!(compactions.get(room, "code").is_none());
    assert!(compactions.lines(room).is_none());
    app.close().await.unwrap();
    drop(app);

    let fresh = Application::open(&settings, String::new()).await.unwrap();
    turn_operation(&fresh, "new-room").await;
    let request = mock.requests.lock().unwrap().last().unwrap().to_string();
    assert!(!request.contains(SUMMARY));
    assert!(!request.contains("earlier messages compacted"));
    fresh.close().await.unwrap();
}

#[tokio::test]
async fn a_new_named_room_clears_orphaned_files_from_an_earlier_release() {
    let (project, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mock = Mock::start(vec![]).await;
    let mut settings = settings(project.path(), state.path(), &mock.base_url);
    settings.context_window = Some(200_000);
    let history = crate::storage::project_directory(&settings.state_dir, &settings.workspace);
    let name = crate::digest::sha256_hex("main");
    let compactions = history.join("compactions");
    let attachments = history.join("attachments").join(&name);
    let plans = history.join("plans");
    for dir in [&compactions, &attachments, &plans] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let record = compactions.join(format!("{}.json", &name[..32]));
    let summary =
        json!({"agents":{"code":{"from":1,"summary":SUMMARY,"snapshot":null,"summarized":2}}});
    std::fs::write(&record, summary.to_string()).unwrap();
    let neighbor = compactions.join("unrelated.json");
    std::fs::write(&neighbor, summary.to_string()).unwrap();
    std::fs::write(attachments.join("old.png"), b"old attachment").unwrap();
    let key = crate::digest::sha256_hex(serde_json::to_vec(&("main", "retired")).unwrap());
    let plan = plans.join(format!("{key}.json"));
    std::fs::write(
        &plan,
        br#"{"version":1,"room":"main","agent":"retired","selected":null,"plans":{}}"#,
    )
    .unwrap();

    let app = Application::open(&settings, String::new()).await.unwrap();
    turn_operation(&app, "fresh").await;
    assert!(
        !mock.requests.lock().unwrap()[0]
            .to_string()
            .contains(SUMMARY)
    );
    assert!(!record.exists() && !attachments.exists() && !plan.exists());
    assert!(neighbor.exists());
    app.close().await.unwrap();
}
