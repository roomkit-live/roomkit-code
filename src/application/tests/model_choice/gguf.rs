//! The local picker accepts a download only after every shard verifies.
use super::*;
use axum::{Json, Router, routing::get};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const REV: &str = "1234567890123456789012345678901234567890";
const FIRST: &str = "quant/example-Q6_K-00001-of-00002.gguf";
const LAST: &str = "quant/example-Q6_K-00002-of-00002.gguf";

#[derive(Default)]
struct Gate {
    requests: std::sync::atomic::AtomicUsize,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

async fn hub(
    bad: Arc<AtomicBool>,
    gate: Option<Arc<Gate>>,
) -> (url::Url, tokio::task::JoinHandle<()>) {
    let repo = || async {
        let siblings: Vec<_> = [(FIRST, b"one"), (LAST, b"two")]
            .iter()
            .map(|(name, data)| {
                serde_json::json!({
                    "rfilename":name, "lfs":{"sha256": crate::digest::sha256_hex(data), "size":3 }
                })
            })
            .collect();
        Json(serde_json::json!({"sha":REV,"siblings":siblings}))
    };
    let routes = Router::new()
        .route(
            "/api/models",
            get(
                |axum::extract::Query(query): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    assert_eq!(query["filter"], "gguf");
                    let text = serde_json::json!({"id":"example/coder","downloads":100});
                    let vision = serde_json::json!({"id":"example/vision","downloads":50});
                    let found = match query.get("pipeline_tag").map(String::as_str) {
                        Some("text-generation") => vec![text],
                        Some("image-text-to-text") => vec![vision],
                        _ => vec![text, vision, serde_json::json!({"id":"example/voice"})],
                    };
                    Json(found)
                },
            ),
        )
        .route("/api/models/example/coder", get(repo))
        .route(
            "/api/models/example/empty",
            get(|| async {
                Json(serde_json::json!({"sha":REV,"siblings":[{"rfilename":"README.md"}]}))
            }),
        )
        .route(
            &format!("/api/models/example/coder/revision/{REV}"),
            get(repo),
        )
        .route(
            &format!("/example/coder/resolve/{REV}/{FIRST}"),
            get(|| async { "one" }),
        )
        .route(
            &format!("/example/coder/resolve/{REV}/{LAST}"),
            get(move || async move {
                if let Some(gate) = gate {
                    gate.requests.fetch_add(1, Ordering::Relaxed);
                    gate.entered.notify_one();
                    gate.release.notified().await;
                }
                if bad.load(Ordering::Relaxed) {
                    "bad"
                } else {
                    "two"
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    (
        url,
        tokio::spawn(async move {
            axum::serve(listener, routes).await.unwrap();
        }),
    )
}

#[tokio::test]
async fn gguf_search_download_retry_select_and_offline_resume() {
    let bad = Arc::new(AtomicBool::new(true));
    let (url, server) = hub(bad.clone(), None).await;
    let cache = tempfile::tempdir().unwrap();
    let cache_dir = cache.path().join("hub");
    let blobs = cache_dir.join("models--example--coder/blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    let first_blob = blobs.join(crate::digest::sha256_hex(b"one"));
    std::fs::write(&first_blob, b"bad").unwrap();
    crate::local_models::TEST_HUB
        .scope((url.clone(), cache_dir.clone()), async {
            let workspace = tempfile::tempdir().unwrap();
            let state = tempfile::tempdir().unwrap();
            let initial = workspace.path().join("initial.gguf");
            std::fs::write(&initial, b"fixture").unwrap();
            let mut config = settings(workspace.path(), state.path(), "http://localhost");
            config.provider = crate::providers::ProviderKind::LlamaCpp;
            config.model = initial.display().to_string();
            config.base_url.clear();
            let mut app = Application::open(&config, String::new()).await.unwrap();
            let picker = model(&app, "").await;
            let action = &offered(&picker).1[0].value;
            let result = search(&app, "model", action, "coder").await;
            assert!(!found(&result).iter().any(|c| c.label == "example/voice"));
            assert_eq!(found(&result)[1].label, "example/vision");
            assert_eq!(found(&result)[1].description, "Answers questions about text and images · 50 downloads");
            let all = &offered(&picker).1.iter().find(|c| c.label == "Search all GGUF models").unwrap().value;
            let any = search(&app, "model", all, "coder").await;
            assert!(found(&any).iter().any(|c| c.label == "example/voice"));
            let repo = &found(&result)[0].value;
            let files = model(&app, repo).await;
            assert!(matches!(&files, CommandResult::Events(events)
                if matches!(&events[..], [Event::Choices { title, .. }] if title.starts_with("example/coder · Sizes include all parts"))));
            let choice = &offered(&files).1[0];
            assert_eq!(choice.label, "Higher precision · Q6_K");
            assert!(choice.description.contains("6 B"));
            assert!(choice.value.ends_with(FIRST));
            let selected = &choice.value;
            let mut changes = app.profiles.local_models.downloads.changes.subscribe();
            let _ = model(&app, selected).await;
            background::wait_status(&app, &mut changes, "SHA-256").await;
            assert_eq!(std::fs::read(&first_blob).unwrap(), b"one");
            assert!(!offered(&model(&app, "").await).1.iter().any(|item| item.value.starts_with("gguf - use ")), "no partial model");
            bad.store(false, Ordering::Relaxed);
            let _ = model(&app, selected).await;
            background::wait_status(&app, &mut changes, "ready to select").await;
            let CommandResult::Switch(view) = model(&app, selected).await else {
                panic!("Expected model switch")
            };
            let id = format!("hf://example/coder@{REV}/{FIRST}");
            assert_eq!(view.model.as_ref().unwrap().model, id);
            assert_eq!(view.model.as_ref().unwrap().label(), "example · Q6_K");
            assert_eq!(
                view.model.as_ref().unwrap().context_limit_hint.as_deref(),
                Some("/model → Agent context capacity")
            );
            app.view = *view;
            let path = cache_dir.join("models--example--coder/snapshots").join(REV);
            assert_eq!(std::fs::read(path.join(LAST)).unwrap(), b"two");
            // Windows lets few users create a link: it may be another name of the blob.
            #[cfg(unix)]
            assert_eq!(
                std::fs::read_link(path.join(LAST)).unwrap(),
                std::path::Path::new("../../../blobs").join(crate::digest::sha256_hex(b"two"))
            );
            let refs = cache_dir.join("models--example--coder/refs/main");
            assert_eq!(std::fs::read_to_string(refs).unwrap(), REV);
            check_agent_forms(&app, &id).await;
            server.abort();
            app.close().await.unwrap();
            drop(app);
            let moved = cache.path().join("moved-cache");
            std::fs::rename(&cache_dir, &moved).unwrap();
            let missing = Application::open(&config, String::new()).await.unwrap();
            let message = missing.view.submission_error.as_deref().unwrap();
            assert!(message.contains("example · Q6_K"), "{message}");
            assert!(message.contains("/models") && !message.contains("hf://") && !message.contains(REV));
            missing.close().await.unwrap();
            drop(missing);
            crate::local_models::TEST_HUB
                .scope((url, moved), async {
                    let app = Application::open(&config, String::new()).await.unwrap();
                    assert_eq!(app.view.model.as_ref().unwrap().model, id);
                    let offline = model(&app, "").await;
                    assert!(
                        offered(&offline)
                            .1
                            .iter()
                            .any(|c| c.value == *selected && c.description.contains(&REV[..12]))
                    );
                    assert!(matches!(
                        model(&app, selected).await,
                        CommandResult::Switch(_)
                    ));
                    app.close().await.unwrap();
                })
                .await;
        })
        .await;
}

async fn check_agent_forms(app: &Application, id: &str) {
    let add = submit_profile(
        app,
        "providers",
        "add",
        &[
            ("id", "offline"),
            ("kind", "llamacpp"),
            ("auth", "none"),
            ("url", ""),
        ],
    )
    .await
    .unwrap();
    let cached = &offered(&add)
        .1
        .iter()
        .find(|c| c.label == FIRST)
        .unwrap()
        .value;
    let new = opened(&invoke(app, "providers", cached).await);
    assert_eq!(new["model"], id);
    assert_eq!(new["provider"], "offline");
    let agents = invoke(app, "agents", "models:code").await;
    let choice = &offered(&agents)
        .1
        .iter()
        .find(|c| c.label == FIRST)
        .unwrap()
        .value;
    let edit = opened(&invoke(app, "agents", choice).await);
    assert_eq!(edit["id"], "code");
    assert_eq!(edit["model"], id);
}

#[tokio::test]
async fn gguf_search_opens_a_typed_repository_and_returns_to_its_query() {
    let (url, server) = hub(Arc::new(AtomicBool::new(false)), None).await;
    let cache = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    crate::local_models::TEST_HUB.scope((url, cache.path().into()), async {
        let app = open_local(workspace.path(), state.path()).await;
        let missing = search(&app, "model", "gguf - search", "example/missing").await;
        let typed = &found(&missing)[0];
        assert_eq!((typed.label.as_str(), typed.description.as_str()), ("example/missing", "Open this repository"));
        let refused = profile_command(&app, Command::Invoke { name: "model".into(), arguments: typed.value.clone() }).await.unwrap_err();
        assert!(refused.to_string().contains("404"));
        let empty = search(&app, "model", "gguf - search", "example/empty").await;
        let files = model(&app, &found(&empty)[0].value).await;
        let (_, [back]) = offered(&files) else { panic!("Expected only the way back, not {files:?}") };
        assert_eq!(back.label, "Back to search");
        let CommandResult::Events(events) = model(&app, &back.value).await else { panic!("Expected a search") };
        assert!(matches!(&events[..], [Event::Search { search, .. }] if search.query == "example/empty"));
        app.close().await.unwrap();
    }).await;
    server.abort();
}

async fn open_local(root: &std::path::Path, state: &std::path::Path) -> Application {
    std::fs::write(root.join("initial.gguf"), b"fixture").unwrap();
    let mut config = settings(root, state, "http://localhost");
    config.base_url.clear();
    config.provider = crate::providers::ProviderKind::LlamaCpp;
    config.model = "initial.gguf".into();
    Application::open(&config, String::new()).await.unwrap()
}

mod background;
mod effort;
mod generation;
mod manage;

#[tokio::test]
async fn local_reasoning_budget_round_trips_and_respects_the_output_limit() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open_local(root.path(), state.path()).await;
    assert_eq!(
        opened(&invoke(&app, "agents", "edit:code").await)["thinking_budget"],
        ""
    );
    for (value, expected) in [
        ("4096", "less than the output budget (4096"),
        ("-1", "nonnegative"),
    ] {
        let err = submit_profile(&app, "agents", "edit:code", &[("thinking_budget", value)])
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains(expected), "{err}");
    }
    edit_profile(
        &mut app,
        "agents",
        "edit:code",
        &[("output", "4096"), ("thinking_budget", "1024")],
    )
    .await;
    app.close().await.unwrap();
    let mut app = open_local(root.path(), state.path()).await;
    assert_eq!(
        opened(&invoke(&app, "agents", "edit:code").await)["thinking_budget"],
        "1024"
    );
    for value in ["0", ""] {
        edit_profile(
            &mut app,
            "agents",
            "edit:code",
            &[("thinking_budget", value)],
        )
        .await;
        assert_eq!(
            opened(&invoke(&app, "agents", "edit:code").await)["thinking_budget"],
            value
        );
    }
    app.close().await.unwrap();
}

#[tokio::test]
async fn gguf_local_model_switch_keeps_the_agent_context_and_allows_editing_it() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    for name in ["original.gguf", "another.gguf"] {
        std::fs::write(root.path().join(name), b"fixture").unwrap();
    }
    let mut config = settings(root.path(), state.path(), "http://localhost");
    config.provider = crate::providers::ProviderKind::LlamaCpp;
    config.base_url.clear();
    config.model = "original.gguf".into();
    config.context_window = Some(131_072);
    let mut app = Application::open(&config, String::new()).await.unwrap();
    let CommandResult::Switch(next) = model(&app, "another.gguf").await else {
        panic!("Expected switch")
    };
    app.view = *next;
    assert_eq!(app.view.context_capacity, Some(131_072));
    let menu = model(&app, "").await;
    let context = &offered(&menu)
        .1
        .iter()
        .find(|c| c.label == "Agent context capacity")
        .unwrap()
        .value;
    let CommandResult::Switch(next) = submit_profile(&app, "model", context, &[("context", "96K")])
        .await
        .unwrap()
    else {
        panic!("Expected refreshed capacity")
    };
    assert_eq!(next.model.as_ref().unwrap().model, "another.gguf");
    assert_eq!(next.context_capacity, Some(98_304));
    app.close().await.unwrap();
    drop(app);
    let app = Application::open(&config, String::new()).await.unwrap();
    assert_eq!(app.view.model.as_ref().unwrap().model, "another.gguf");
    assert_eq!(app.view.context_capacity, Some(98_304));
    app.close().await.unwrap();
}

#[tokio::test]
async fn local_gguf_image_input_requires_a_projector_and_survives_restart() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let weights = workspace.path().join("fixture.gguf");
    std::fs::write(&weights, b"fixture").unwrap();
    let mut config = settings(workspace.path(), state.path(), "http://localhost");
    config.base_url.clear();
    config.provider = crate::providers::ProviderKind::LlamaCpp;
    config.model = weights.display().to_string();
    let mut app = Application::open(&config, String::new()).await.unwrap();
    let vision = [("vision", "enabled")];
    let missing = submit_profile(&app, "agents", "edit:code", &vision)
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("mmproj-F16.gguf"), "{missing}");
    assert!(!app.view.can_attach_images);
    std::fs::write(workspace.path().join("mmproj-F16.gguf"), b"projector").unwrap();
    edit_profile(&mut app, "agents", "edit:code", &vision).await;
    assert!(app.view.can_attach_images);
    app.close().await.unwrap();
    drop(app);
    let mut app = Application::open(&config, String::new()).await.unwrap();
    assert!(app.view.can_attach_images);
    edit_profile(&mut app, "agents", "edit:code", &[("vision", "disabled")]).await;
    assert!(!app.view.can_attach_images);
    app.close().await.unwrap();
}

#[tokio::test]
async fn hub_vision_profile_can_be_saved_and_reopened_offline_without_a_projector() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = cache
        .path()
        .join("models--example--model/snapshots")
        .join(REV);
    std::fs::create_dir_all(&root).unwrap();
    let weights = root.join("fixture.gguf");
    std::fs::write(&weights, b"fixture").unwrap();
    let url = url::Url::parse("http://127.0.0.1:1/").unwrap();
    crate::local_models::TEST_HUB
        .scope((url, cache.path().into()), async {
            let mut config = settings(workspace.path(), state.path(), "http://localhost");
            config.base_url.clear();
            config.provider = crate::providers::ProviderKind::LlamaCpp;
            config.model = weights.display().to_string();
            let mut app = Application::open(&config, String::new()).await.unwrap();
            edit_profile(&mut app, "agents", "edit:code", &[("vision", "enabled")]).await;
            app.close().await.unwrap();
            drop(app);
            let app = Application::open(&config, String::new()).await.unwrap();
            assert!(app.view.can_attach_images);
            app.close().await.unwrap();
        })
        .await;
}

#[cfg(unix)]
#[tokio::test]
async fn llama_server_path_can_be_saved_corrected_and_cleared_on_the_connection() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let app = open_local(workspace.path(), state.path()).await;
    let connection = opened(&invoke(&app, "agents", "edit:code").await)["provider"].clone();
    let edit = format!("edit:{connection}");
    assert_eq!(
        opened(&invoke(&app, "providers", &edit).await)["llama_binary"],
        ""
    );
    let path = workspace.path().join("server with spaces");
    let selected = [("llama_binary", path.to_str().unwrap())];
    std::fs::write(&path, b"fixture").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let err = submit_profile(&app, "providers", &edit, &selected)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("executable llama-server file"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    submit_profile(&app, "providers", &edit, &selected)
        .await
        .unwrap();
    app.close().await.unwrap();
    drop(app);
    std::fs::remove_file(&path).unwrap();
    let app = open_local(workspace.path(), state.path()).await;
    assert_eq!(
        opened(&invoke(&app, "providers", &edit).await)["llama_binary"],
        path.to_str().unwrap()
    );
    submit_profile(&app, "providers", &edit, &[("llama_binary", "")])
        .await
        .unwrap();
    assert_eq!(
        opened(&invoke(&app, "providers", &edit).await)["llama_binary"],
        ""
    );
    app.close().await.unwrap();
}
