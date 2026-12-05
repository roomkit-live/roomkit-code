use super::*;
use axum::{Json, Router, response::IntoResponse, routing::post};
use futures_util::StreamExt;
use roomkit_ai::{AiContentPart, AiMessage, AiRole, AiTextPart, AiThinkingPart};
use serde_json::{Value, json};

#[tokio::test]
async fn gguf_sampling_reaches_chat_and_streaming_requests() -> crate::Result<()> {
    let (sent, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let endpoint = Router::new().route("/v1/chat/completions", post(move |Json(body): Json<Value>| {
        let sent = sent.clone();
        async move {
            let streaming = body["stream"] == true;
            let _ = sent.send(body);
            if streaming {
                ([("Content-Type", "text/event-stream")], "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").into_response()
            } else {
                Json(json!({"choices":[{"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]})).into_response()
            }
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let mut config = LlamaCppConfig::new("test.gguf");
    config.port = Some(listener.local_addr()?.port());
    let fixture = tokio::spawn(async move { axum::serve(listener, endpoint).await });
    let generation = Generation {
        temperature: Some(0.7),
        top_p: Some(0.80),
        top_k: Some(20),
        min_p: Some(0.0),
        presence_penalty: Some(1.5),
        repetition_penalty: Some(1.0),
        reasoning_effort: Some("off".into()),
        preserve_thinking: Some(true),
        enable_thinking: None,
    };
    generation.configure_server(&mut config);
    assert_eq!(
        config.extra_args,
        ["--chat-template-kwargs", r#"{"preserve_thinking":true}"#]
    );
    let managed = LlamaCpp::new(config)?;
    let wire = generation.wire(&managed, 4096, std::time::Duration::from_secs(5))?;
    let context = AiContext {
        messages: vec![
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContentPart::Thinking(AiThinkingPart::new("previous thought")),
                    AiContentPart::Text(AiTextPart::new("previous answer")),
                ],
            ),
            AiMessage::new(AiRole::User, "hello"),
        ],
        ..Default::default()
    };
    let request = generation.request(&context);
    assert_eq!(wire.generate(&request).await?.content, "ok");
    let mut stream = wire.generate_structured_stream(&request);
    while let Some(event) = stream.next().await {
        event?;
    }
    for _ in 0..2 {
        let body = requests.recv().await.ok_or("missing wire request")?;
        assert_eq!(body["messages"][0]["reasoning_content"], "previous thought");
        assert_eq!(
            body["chat_template_kwargs"],
            json!({"enable_thinking":false})
        );
        for (key, expected) in [
            ("temperature", json!(0.7)),
            ("top_p", json!(0.8)),
            ("top_k", json!(20)),
            ("min_p", json!(0.0)),
            ("presence_penalty", json!(1.5)),
            ("repeat_penalty", json!(1.0)),
            ("max_tokens", json!(4096)),
        ] {
            assert_eq!(body[key], expected, "{key}");
        }
    }
    let default_wire =
        Generation::default().wire(&managed, 4096, std::time::Duration::from_secs(5))?;
    default_wire.generate(&context).await?;
    let defaults = requests.recv().await.ok_or("missing default request")?;
    assert!(defaults.get("temperature").is_none());
    fixture.abort();
    Ok(())
}

#[test]
fn gguf_thinking_defaults_yield_to_turn_controls() {
    let input = AiContext::default();
    assert!(matches!(
        Generation::default().request(&input),
        Cow::Borrowed(_)
    ));
    let model = Generation {
        reasoning_effort: Some("high".into()),
        ..Default::default()
    };
    assert_eq!(
        model.request(&input).reasoning_effort.as_deref(),
        Some("high")
    );
    let title = AiContext {
        thinking_budget: Some(0),
        enable_thinking: Some(false),
        ..Default::default()
    };
    assert_eq!(model.request(&title).reasoning_effort, None);
    let off = AiContext {
        reasoning_effort: Some("off".into()),
        thinking_budget: Some(512),
        ..Default::default()
    };
    let request = model.request(&off);
    assert_eq!(request.enable_thinking, Some(false));
    assert_eq!(request.thinking_budget, Some(0));
    let low = AiContext {
        reasoning_effort: Some("low".into()),
        ..Default::default()
    };
    assert_eq!(model.request(&low).reasoning_effort.as_deref(), Some("low"));
    let disabled_model = Generation {
        reasoning_effort: Some("off".into()),
        ..Default::default()
    };
    let enabled = AiContext {
        enable_thinking: Some(true),
        ..Default::default()
    };
    let request = disabled_model.request(&enabled);
    assert_eq!(request.enable_thinking, Some(true));
    assert_eq!(request.reasoning_effort, None);
}
