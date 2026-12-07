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

fn check_setup(setup: &Value) -> Result<()> {
    assert_eq!(setup["model"], "models/gemini-4-live");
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

async fn conversation(mut socket: WebSocket) -> Result<()> {
    check_setup(&receive(&mut socket).await?["setup"])?;
    send(&mut socket, json!({"setupComplete":{}})).await?;
    let history = receive(&mut socket).await?;
    assert_eq!(
        history["clientContent"],
        json!({"turns":[{"role":"model","parts":[{"text":"Earlier result"}]}],"turnComplete":false})
    );
    let typed = receive(&mut socket).await?;
    assert_eq!(typed["clientContent"]["turnComplete"], false);
    assert_eq!(
        typed.pointer("/clientContent/turns/0/parts/0/text"),
        Some(&json!("User at the keyboard: use Rust"))
    );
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
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let mut config = GeminiLiveConfig::new("local-fixture");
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
        conversation(socket).await
    });
    let mut call = Call::open(
        "existing-room",
        vec![json!({"role":"assistant","text":"Earlier result"})],
        provider::Adapter::GeminiLive,
        "Kore".into(),
        Arc::new(GeminiLiveProvider::new(config)?),
        Arc::new(MockRealtimeTransport::new()),
        |_| {},
    )?;
    let result = tokio::time::timeout(Duration::from_secs(8), async {
        let mut recorded = false;
        loop {
            tokio::select!{
                biased;
                checked = &mut server => return checked?,
                event = call.events.recv() => match event {
                    Some(Heard::Listening) => call.context.send("User at the keyboard: use Rust".into()).await?,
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
