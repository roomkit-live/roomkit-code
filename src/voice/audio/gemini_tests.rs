//! Drive the native Gemini adapter through the same channel as the desktop and terminal.
use super::*;
use futures_util::{SinkExt, StreamExt};
use roomkit_providers_gemini::live::{GeminiLiveConfig, GeminiLiveProvider};
use roomkit_realtime::MockRealtimeTransport;
use serde_json::{Value, json};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{Message, handshake::server::Request},
};

type WebSocket = WebSocketStream<tokio::net::TcpStream>;

async fn receive(socket: &mut WebSocket) -> Result<Value> {
    let frame = socket.next().await.ok_or("Voice socket closed early")??;
    Ok(serde_json::from_str(frame.to_text()?)?)
}

async fn send(socket: &mut WebSocket, value: Value) -> Result<()> {
    Ok(socket.send(Message::Text(value.to_string().into())).await?)
}

fn check_setup(setup: &Value, model: &str) -> Result<()> {
    assert_eq!(setup["model"], format!("models/{model}"));
    assert_eq!(
        setup.pointer("/generationConfig/speechConfig/voiceConfig/prebuiltVoiceConfig/voiceName"),
        Some(&json!("Kore"))
    );
    let declarations = setup
        .pointer("/tools/0/functionDeclarations")
        .and_then(Value::as_array)
        .ok_or("No coding tool in setup")?;
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0]["name"], CONSULT);
    Ok(())
}

const PREVIEWS: [&str; 2] = ["Wrong guess", "Run the tests please"];

async fn send_previews(socket: &mut WebSocket) -> Result<()> {
    // Wait for each composer update before the server is allowed to send the next one.
    for text in PREVIEWS {
        send(
            socket,
            json!({"serverContent":{"interimInputTranscription":{"text":text}}}),
        )
        .await?;
        let ack = receive(socket).await?;
        assert_eq!(
            ack.pointer("/clientContent/turns/0/parts/0/text"),
            Some(&json!(text))
        );
    }
    Ok(())
}

async fn conversation(mut socket: WebSocket, model: &str) -> Result<()> {
    check_setup(&receive(&mut socket).await?["setup"], model)?;
    send(&mut socket, json!({"setupComplete":{}})).await?;
    let history = receive(&mut socket).await?;
    let (role, text) = if model == "gemini-live-1" {
        ("user", "[Assistant previously said] Earlier result")
    } else {
        ("model", "Earlier result")
    };
    assert_eq!(
        history["clientContent"],
        json!({"turns":[{"role":role,"parts":[{"text":text}]}],"turnComplete":false})
    );
    let typed = receive(&mut socket).await?;
    assert_eq!(typed["clientContent"]["turnComplete"], false);
    assert_eq!(
        typed.pointer("/clientContent/turns/0/parts/0/text"),
        Some(&json!("User at the keyboard: use Rust"))
    );
    send_previews(&mut socket).await?;
    send(
        &mut socket,
        json!({"serverContent":{"inputTranscription":{"text":"Run the tests"}}}),
    )
    .await?;
    send(
        &mut socket,
        json!({"toolCall":{"functionCalls":[{"id":"coding-1","name":CONSULT,"args":{}}]}}),
    )
    .await?;
    let result = receive(&mut socket).await?;
    assert_eq!(
        result.pointer("/toolResponse/functionResponses/0"),
        Some(&json!({"id":"coding-1","name":CONSULT,"response":{"result":"All tests passed"}}))
    );
    Ok(())
}

#[tokio::test]
async fn gemini_resumes_the_room_and_delegates_its_recorded_request() -> Result<()> {
    exercise("gemini-4-live").await?;
    exercise("gemini-live-1").await?;
    exercise(provider::DUPLEX).await
}

async fn duplex(mut socket: WebSocket) -> Result<()> {
    let create = receive(&mut socket).await?;
    assert_eq!(create["model"], provider::DUPLEX);
    assert_eq!(create["input"][0]["content"][0]["text"], "Earlier result");
    assert_eq!(create["tools"][0]["name"], CONSULT);
    for frame in [
        json!({"event_type":"interaction.created","interaction_id":"i"}),
        json!({"event_type":"output.transcript.start","transcript_id":"u","source":"user"}),
        json!({"event_type":"output.transcript.delta","transcript_id":"u","text":"Run the tests","transcription_type":"final"}),
        json!({"event_type":"output.transcript.stop","transcript_id":"u"}),
        json!({"event_type":"function_call","call_id":"f","name":CONSULT,"arguments":{}}),
    ] {
        send(&mut socket, frame).await?;
    }
    let reply = receive(&mut socket).await?;
    assert_eq!(reply["event_type"], "function_result");
    assert_eq!(reply["result"], "All tests passed");
    Ok(())
}

async fn exercise(model: &'static str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let mut config = GeminiLiveConfig::new("local-fixture");
    config.model = model.into();
    config.base_url = format!("ws://{}", listener.local_addr()?);
    let mut server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        #[expect(
            clippy::result_large_err,
            reason = "tungstenite specifies the HTTP response error for handshake callbacks"
        )]
        let socket = accept_hdr_async(stream, |request: &Request, response| {
            assert_eq!(request.headers()["x-goog-api-key"], "local-fixture");
            Ok(response)
        })
        .await?;
        if model == provider::DUPLEX {
            duplex(socket).await
        } else {
            conversation(socket, model).await
        }
    });
    let mut call = Call::open(
        "existing-room",
        vec![json!({"role":"assistant","text":"Earlier result"})],
        provider::Adapter::GeminiLive,
        "Kore".into(),
        |preview| {
            let provider = GeminiLiveProvider::new(config)?;
            provider.on_input_preview(preview);
            Ok(Arc::new(provider))
        },
        Arc::new(MockRealtimeTransport::new()),
        |_| {},
    )?;
    let result = tokio::time::timeout(Duration::from_secs(8), async {
        let mut recorded = false;
        let mut warned = false;
        let mut updates = call.preview.clone();
        let mut previews = PREVIEWS.into_iter();
        loop {
            tokio::select!{
                biased;
                checked = &mut server => { checked??; assert_eq!(warned, model == provider::DUPLEX); return Ok(()); },
                Ok(()) = updates.changed(), if model != provider::DUPLEX && previews.len() > 0 => {
                    let expected = previews.next().ok_or("Unexpected preview")?;
                    assert_eq!(call.indicator(),Some(format!("Mic › {expected}")));
                    assert!(call.preview.borrow().recorded.is_none());
                    call.context.send(expected.to_owned()).await?;
                }
                event = call.events.recv() => match event {
                    Some(Heard::Listening) => call.context.send("User at the keyboard: use Rust".into()).await?,
                    Some(Heard::Warning(text)) if text.contains("typed updates") => {
                        assert!(!text.contains("use Rust"));
                        warned = true;
                    }
                    Some(Heard::User{text,recorded: receipt}) => {
                        assert_eq!(text,"Run the tests");
                        assert!(!recorded);
                        recorded = true;
                        assert_eq!(call.indicator().as_deref(), Some("Mic › Run the tests"));
                        receipt.send_replace(Some(Ok(4)));
                        assert_eq!(call.indicator().as_deref(), Some("Mic · listening"));
                    }
                    Some(Heard::Delegate(answer)) => {
                        assert!(recorded);
                        answer.send_replace(Some("All tests passed".into()));
                    }
                    Some(Heard::Ended(reason)) => return Err(reason.into()),
                    None => return Err("Voice disconnected".into()),
                    _ => {}
                }
            }
        }
    }).await;
    while call.closing_event().await.is_some() {}
    server.abort();
    result?
}
