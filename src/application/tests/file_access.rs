use super::*;
use crate::resolve::Resolve as _;
use roomkit_tui::protocol::FormValues;
use roomkit_tui_engine::{CommandHandler, CommandResult};

#[tokio::test]
async fn folder_form_can_be_corrected_and_the_sidebar_reflects_the_new_grant() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    turn_operation(&app, "before-grant").await;
    let router = app.router(project.path());
    let dispatch = |command| {
        router.handle(
            Request::new(RequestId::new(1), "access", app.view.room.as_str(), command),
            app.view.clone(),
        )
    };
    let CommandResult::Events(events) = dispatch(Command::Invoke {
        name: "access".into(),
        arguments: "add".into(),
    })
    .await
    .unwrap() else {
        panic!("expected an access form")
    };
    let [Event::Form { form, .. }] = events.as_slice() else {
        panic!("expected an access form")
    };
    let submit = |id: &str, path: &str| {
        let mut values = FormValues::new();
        values.insert("path", path);
        values.insert("mode", "read");
        values.insert("scope", "conversation");
        Command::SubmitForm {
            name: "access".into(),
            form: id.into(),
            values: Box::new(values),
        }
    };
    assert!(dispatch(submit("expired", "/")).await.is_err());
    assert!(dispatch(submit(&form.id, "relative")).await.is_err());
    let result = dispatch(submit(&form.id, folder.path().to_str().unwrap()))
        .await
        .unwrap();
    assert!(
        matches!(&result,CommandResult::Events(events) if matches!(&events[..],[Event::Panel { panel, .. }] if panel.body.contains("Conversation · read only")))
    );
    let CommandResult::Events(events) = result else {
        panic!("expected events")
    };
    let [Event::Panel { panel, .. }] = events.as_slice() else {
        panic!("expected a panel")
    };
    assert!(!panel.dismiss.is_empty());
    let closed = dispatch(Command::Invoke {
        name: panel.command.clone(),
        arguments: panel.dismiss.clone(),
    })
    .await
    .unwrap();
    assert!(matches!(closed, CommandResult::Events(ref events) if events.is_empty()));
    let (sidebar, _) = app.profiles.sidebar(&app.view).await;
    let section = sidebar
        .sections
        .iter()
        .find(|s| s.title == "File access")
        .unwrap();
    assert!(
        matches!(&section.content, roomkit_tui::protocol::SidebarContent::Entries {entries} if entries[0].label == "1 additional folder")
    );
    turn_operation(&app, "after-grant").await;
    {
        let requests = mock.requests.lock().unwrap();
        let before = requests.first().unwrap()["messages"].as_array().unwrap();
        let after = requests.last().unwrap()["messages"].as_array().unwrap();
        assert!(
            after.starts_with(before),
            "changing access must preserve the previous request prefix"
        );
        let path = folder.path().resolved().unwrap();
        // Quoted by the note, then by the request.
        let quoted = json!(format!("{path:?}")).to_string();
        assert!(
            after[before.len()..]
                .iter()
                .any(|msg| msg.to_string().contains(quoted.trim_matches('"')))
        );
    }
    app.close().await.unwrap();
}
