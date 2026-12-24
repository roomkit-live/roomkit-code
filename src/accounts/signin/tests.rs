#![expect(clippy::unwrap_used, reason = "fixture failures must fail the test")]

use super::*;
use roomkit_tui::protocol::{Actor, CommandSpec, Snapshot};

fn authorization() -> url::Url {
    url::Url::parse(&format!(
        "https://auth.example/authorize?response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&scope=openid+profile+email&code_challenge=fixture&state={}",
        "x".repeat(180)
    )).unwrap()
}

#[test]
#[expect(clippy::cognitive_complexity, reason = "A scenario told in one piece")]
fn sign_in_displays_the_link_and_private_return_field_together() {
    let url = authorization();
    let form = form(Service::ChatGpt, &url);
    assert!(callback_form_id(&form.id));
    assert_ne!(form.id, super::form(Service::ChatGpt, &url).id);
    assert_eq!(form.command, "providers");
    assert!(form.wait_for_completion);
    assert!(form.description_markdown);
    assert!(form.description.contains(url.as_str()));
    assert!(form.description.contains("connection error"));
    // The error page is the expected end from another computer, and Enter
    // sends the address: a person who read neither pasted what follows the
    // `?` and pressed a key that did nothing.
    assert!(form.description.contains("which is expected"));
    assert!(form.description.contains("press Enter"));
    // The line beside the field stays in view on a short terminal, where the
    // instructions scroll: it says what to paste by itself.
    let help = &form.fields[0].help;
    assert!(help.contains("whole address") && help.contains("from http"));
    assert!(help.contains("connection error") && help.chars().count() <= 78);
    assert!(!form.description.contains("SSH"));
    assert_eq!(form.dismiss, format!("chatgpt:dismiss:{}", form.id));
    assert_eq!(form.fields.len(), 1);
    let field = &form.fields[0];
    assert_eq!(field.name, "callback");
    assert_eq!(field.kind, FieldKind::Secret);
    assert!(field.required && field.value.is_empty());
}

fn pending(id: &str) -> Pending {
    Pending {
        room: "room".into(),
        panel: PanelSpec::new(id, "providers", "Sign in", ""),
        remote: None,
        task: None,
    }
}

#[tokio::test]
async fn callback_forms_belong_to_one_conversation_and_one_revision() {
    let state = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(&state.path().join("auth")).unwrap();
    *accounts.pending.lock().await = Some(pending("revision"));
    let mut values = FormValues::new();
    values.insert("callback", "PRIVATE_CALLBACK");
    for (room, form) in [("other-room", "revision"), ("room", "stale")] {
        let error = accounts
            .accept_callback(room, form, &values)
            .await
            .unwrap_err();
        assert!(error.contains("sign-in form"));
        assert!(!error.contains("PRIVATE_CALLBACK"));
    }
    assert_eq!(
        accounts.pending.lock().await.as_ref().unwrap().panel.id,
        "revision"
    );
    accounts.close().await;
}

#[tokio::test]
async fn expiration_and_local_completion_replace_the_open_form_without_submission() {
    let state = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(&state.path().join("auth")).unwrap();
    for (result, expected) in [
        (Err(roomkit_auth::Error::Timeout), "timed out"),
        (
            Ok(Entry {
                id: "account".into(),
                email: None,
                connected: true,
                can_use: true,
            }),
            "Connected as",
        ),
    ] {
        let mut updates = accounts.subscribe();
        let form = form(Service::ChatGpt, &authorization());
        *accounts.pending.lock().await = Some(pending(&form.id));
        let mut session = roomkit_tui::Session::default();
        let mut snapshot = Snapshot::new("room", "Test", Actor::new("agent", "Agent"));
        snapshot
            .commands
            .push(CommandSpec::new("providers", "Providers"));
        session.apply(Event::Snapshot(snapshot));
        session.apply(Event::Form {
            conversation: "room".into(),
            form: form.clone(),
        });
        accounts.finished(Service::ChatGpt, &form.id, result).await;
        updates.changed().await.unwrap();
        session.apply(updates.borrow_and_update().clone().unwrap());
        assert!(session.form().is_none());
        assert!(session.panel().unwrap().spec().body.contains(expected));
    }
    accounts.close().await;
}

#[tokio::test]
async fn dismissing_a_submitted_form_aborts_the_pending_operation_without_waiting() {
    let state = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(&state.path().join("auth")).unwrap();
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finished, stopped) = tokio::sync::oneshot::channel::<()>();
    let mut attempt = pending("revision");
    attempt.task = Some(tokio::spawn(async move {
        let _held_until_cancelled = finished;
        let _ = started.send(());
        std::future::pending::<()>().await;
    }));
    *accounts.pending.lock().await = Some(attempt);
    ready.await.unwrap();
    accounts
        .handle(
            "room",
            Service::ChatGpt,
            super::super::Action::Dismiss("revision"),
        )
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(1), stopped)
            .await
            .unwrap()
            .is_err()
    );
    assert!(accounts.pending.lock().await.is_none());
}

#[test]
fn sign_in_renders_the_exact_browser_destination_as_a_native_terminal_link() {
    let url = authorization();
    let mut session = roomkit_tui::Session::default();
    let mut snapshot = Snapshot::new("room", "Test", Actor::new("agent", "Agent"));
    snapshot
        .commands
        .push(CommandSpec::new("providers", "Providers"));
    session.apply(Event::Snapshot(snapshot));
    session.apply(Event::Form {
        conversation: "room".into(),
        form: form(Service::ChatGpt, &url),
    });
    let renderers = roomkit_tui::render::Renderers::default();
    for width in [40, 100, 140] {
        let frame = roomkit_tui::render::screen(&session, width, 40, &renderers);
        let links: Vec<_> = frame
            .spans
            .iter()
            .flatten()
            .filter(|span| span.hyperlink.is_some())
            .collect();
        assert!(
            links
                .iter()
                .all(|span| span.hyperlink.as_ref().unwrap().url() == url.as_str())
        );
        let linked_text: String = links.iter().map(|span| span.text.as_str()).collect();
        assert!(linked_text.starts_with("Open sign-in page"));
        assert!(linked_text.contains(url.as_str()));
        assert!(frame.lines.join("\n").contains("Paste the return URL"));
    }
}

#[tokio::test]
async fn accounts_that_cannot_be_opened_say_why_where_they_are_used() {
    let accounts = Arc::new(Accounts {
        chatgpt: Err("No store".into()),
        google: Err("No client".into()),
        pending: Mutex::new(None),
        events: watch::channel(None).0,
    });
    for (service, why) in [
        (Service::ChatGpt, "No store"),
        (Service::Google, "No client"),
    ] {
        for action in [Action::Menu, Action::Connect, Action::Logout("id")] {
            let refused = accounts.handle("room", service, action).await;
            assert_eq!(refused.err().as_deref(), Some(why));
        }
    }
    assert!(accounts.token_source("id").is_err_and(|e| e == "No store"));
}
