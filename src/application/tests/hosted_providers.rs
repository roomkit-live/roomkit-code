//! Hosted provider profiles exercised against loopback model endpoints.
use super::*;
use crate::providers::ProviderKind;
use axum::{http::HeaderMap, routing::get};

#[tokio::test]
async fn the_openai_api_shortcut_needs_only_a_key_and_keeps_the_official_endpoint() {
    use roomkit_tui_engine::CommandResult;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(root.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    let imported = saved_provider_id(&settings);
    let result = crate::profiles::FIXED_ENDPOINT_SERVER
        .scope(
            mock.base_url.clone(),
            submit_profile(&app, "providers", "add-openai", &[("key", "fixture-key")]),
        )
        .await
        .unwrap();
    assert!(
        matches!(result, CommandResult::Events(ref events) if serde_json::to_string(events).unwrap().contains("discovered-model"))
    );
    let doc: Value =
        serde_json::from_slice(&std::fs::read(state.path().join("connections.json")).unwrap())
            .unwrap();
    let (id, saved) = doc["profiles"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, p)| p["kind"] == "openai-api")
        .unwrap();
    assert!(uuid::Uuid::parse_str(id).is_ok());
    assert_eq!(saved["kind"], "openai-api");
    assert_eq!(saved["base_url"], "https://api.openai.com/v1");
    assert_eq!(saved["authentication"]["kind"], "stored");
    let CommandResult::Events(events) = profile_command(
        &app,
        Command::Invoke {
            name: "providers".into(),
            arguments: "list".into(),
        },
    )
    .await
    .unwrap() else {
        panic!("expected provider catalogue")
    };
    let Event::Choices { choices, .. } = &events[0] else {
        panic!("expected choices")
    };
    let brand = |value: &str| {
        choices
            .iter()
            .find(|c| c.value == value)
            .unwrap()
            .provider_brand
            .as_deref()
    };
    assert_eq!(brand(&format!("open:{id}")), Some("openai"));
    assert_eq!(brand("add-openai"), Some("openai"));
    assert_eq!(brand("chatgpt:menu"), Some("chatgpt"));
    assert_eq!(brand("subscription:opencode-go"), Some("opencode-go"));
    assert_eq!(brand("google:menu"), Some("google"));
    assert_eq!(brand(&format!("open:{imported}")), None);
    let error = submit_profile(
        &app,
        "providers",
        &format!("edit:{id}"),
        &[("url", &mock.base_url)],
    )
    .await
    .err()
    .unwrap();
    assert!(error.to_string().contains("OpenAI-compatible"));
    app.close().await.unwrap();
}

#[tokio::test]
async fn local_provider_shortcuts_save_without_api_credentials_and_open_model_selection() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mock = Mock::start(vec![]).await;
    let settings = settings(project.path(), state.path(), &mock.base_url);
    let app = Application::open(&settings, String::new()).await.unwrap();
    for kind in [ProviderKind::LlamaCpp, ProviderKind::Uzu] {
        let id = kind.info().id;
        let action = format!("add-local:{id}");
        let result = profile_command(
            &app,
            Command::Invoke {
                name: "providers".into(),
                arguments: action.clone(),
            },
        )
        .await
        .unwrap();
        let roomkit_tui_engine::CommandResult::Events(events) = result else {
            panic!("expected local setup")
        };
        if kind == ProviderKind::Uzu && crate::providers::uzu::check_platform().is_err() {
            assert!(
                matches!(&events[..], [Event::Panel { panel, .. }] if panel.id == "device-hardware")
            );
            continue;
        }
        let [Event::Form { form, .. }] = &events[..] else {
            panic!("expected local form")
        };
        assert!(
            form.fields
                .iter()
                .all(|f| matches!(f.name.as_str(), "label" | "llama_binary"))
        );
        let result = submit_profile(&app, "providers", &action, &[("label", "Local test")])
            .await
            .unwrap();
        assert!(
            matches!(result, roomkit_tui_engine::CommandResult::Events(ref events) if matches!(&events[..], [Event::Choices { .. }] | [Event::Search { .. }]))
        );
        let saved: Value =
            serde_json::from_slice(&std::fs::read(state.path().join("connections.json")).unwrap())
                .unwrap();
        let (key, p) = saved["profiles"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, p)| p["kind"] == id)
            .unwrap();
        assert!(uuid::Uuid::parse_str(key).is_ok());
        assert_eq!(p["label"], "Local test");
        assert_eq!(p["authentication"]["kind"], "none");
    }
    app.close().await.unwrap();
}

async fn choose_and_run(kind: ProviderKind, url: &str, model: &str) {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut settings = settings(root.path(), state.path(), "http://localhost");
    settings.base_url.clear();
    settings.model.clear();
    let mut app = Application::open(&settings, String::new()).await.unwrap();
    add_connection(
        &app,
        &[
            ("id", "hosted"),
            ("kind", kind.info().id),
            ("url", url),
            ("auth", "stored"),
            ("key", "fixture-key"),
        ],
    )
    .await;
    let models = profile_command(
        &app,
        Command::Invoke {
            name: "providers".into(),
            arguments: "test:hosted".into(),
        },
    )
    .await
    .unwrap();
    let roomkit_tui_engine::CommandResult::Events(events) = models else {
        panic!("expected listed models")
    };
    let listed = serde_json::to_string(&events).unwrap();
    assert!(listed.contains(model), "{listed}");
    assert!(!listed.contains("fixture-key"));
    edit_profile(
        &mut app,
        "agents",
        "add",
        &[
            ("id", "hosted-agent"),
            ("provider", "hosted"),
            ("model", model),
            ("output", "4096"),
            ("effort", "high"),
            ("tools", "read"),
        ],
    )
    .await;
    let session = turn(&app).await;
    assert_eq!(
        session.snapshot().unwrap().model.as_ref().unwrap().provider,
        kind.info().engine_name
    );
    app.close().await.unwrap();
}

#[tokio::test]
async fn openrouter_profile_lists_models_and_sends_routed_tool_requests() {
    let mock = Mock::start(vec![]).await;
    choose_and_run(ProviderKind::OpenRouter, &mock.base_url, "discovered-model").await;
    let request = &mock.requests.lock().unwrap()[0];
    assert_eq!(mock.headers.lock().unwrap()[0], "Bearer fixture-key");
    assert_eq!(request["model"], "discovered-model");
    assert_eq!(request["max_tokens"], 4096);
    assert_eq!(request["reasoning"]["effort"], "high");
    assert!(request["tools"].is_array());
    assert!(request.get("temperature").is_none());
}

#[tokio::test]
async fn gemini_profile_lists_models_and_sends_native_streaming_requests() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let model = "gemini-3.8-flash";
    let router = Router::new()
        .route(
            "/v1beta/models",
            get(move |headers: HeaderMap| async move {
                assert_eq!(headers["x-goog-api-key"], "fixture-key");
                Json(json!({"models":[{
                    "name":format!("models/{model}"), "inputTokenLimit":32768,
                    "supportedGenerationMethods":["generateContent"]
                }]}))
            }),
        )
        .route(
            "/v1beta/models/gemini-3.8-flash:streamGenerateContent",
            post(gemini_answer),
        );
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    crate::profiles::GEMINI_SERVER
        .scope(address, choose_and_run(ProviderKind::Gemini, "", model))
        .await;
    task.abort();
}

async fn gemini_answer(
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ([(&'static str, &'static str); 1], String) {
    assert_eq!(headers["x-goog-api-key"], "fixture-key");
    assert!(!headers.contains_key("authorization"));
    assert_eq!(body["generationConfig"]["maxOutputTokens"], 4096);
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinking_level"],
        "HIGH"
    );
    assert!(body["tools"].is_array());
    let chunk = json!({"candidates":[{"content":{"role":"model","parts":[{"text":"Project inspected."}]},"finishReason":"STOP"}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {chunk}\n\n"),
    )
}
