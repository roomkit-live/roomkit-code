use super::*;
use roomkit_ai::{
    AiMessage, AiResponse, AiRole, AiTool, StreamDone, StreamTextDelta, StreamThinkingDelta,
    StreamToolCall,
};
use roomkit_providers_python_forms::Form;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Fixture {
    waiting: CancellationToken,
    cancelled: CancellationToken,
}

impl AiProvider for Fixture {
    fn model_name(&self) -> &str {
        "fixture"
    }

    async fn generate(&self, _: &AiContext) -> Result<AiResponse, ProviderError> {
        Err("expected a structured stream".into())
    }

    fn generate_structured_stream<'a>(&'a self, ctx: &'a AiContext) -> ProviderStream<'a> {
        Box::pin(async_stream::stream! {
            let prompt = ctx.messages[0].text();
            if prompt == "wait" {
                let _on_drop = self.cancelled.clone().drop_guard();
                self.waiting.cancel();
                std::future::pending::<()>().await;
            }
            yield Ok(StreamEvent::ThinkingDelta(StreamThinkingDelta::new(ctx.reasoning_effort.as_deref().unwrap_or_default())));
            yield Ok(StreamEvent::TextDelta(StreamTextDelta::new(prompt)));
            yield Ok(StreamEvent::ToolCall(StreamToolCall::new("call-1", &ctx.tools[0].name)));
            yield Ok(StreamEvent::Done(StreamDone::default()));
        })
    }
}

async fn send(control: &UnixStream, prompt: &str) -> crate::Result<UnixStream> {
    let mut socket = channel::open(control).await?;
    let request = AiContext {
        messages: vec![AiMessage::new(AiRole::User, prompt)],
        reasoning_effort: Some("medium".into()),
        tools: vec![AiTool::new("read", "Read a file")?],
        ..Default::default()
    };
    wire::write(&mut socket, &request.written()).await?;
    Ok(socket)
}

#[tokio::test]
async fn overlapping_rooms_have_independent_streams_and_cancellation() -> crate::Result<()> {
    let fixture = Arc::new(Fixture::default());
    let (client, control) = UnixStream::pair()?;
    let worker = {
        let fixture = fixture.clone();
        tokio::spawn(async move {
            let mut requests = tokio::task::JoinSet::new();
            while let Some(socket) = channel::accept(&control).await? {
                let fixture = fixture.clone();
                requests.spawn(async move { serve(&*fixture, socket).await });
            }
            while let Some(result) = requests.join_next().await {
                result??;
            }
            Ok::<_, io::Error>(())
        })
    };
    let first = send(&client, "wait").await?;
    tokio::time::timeout(Duration::from_secs(2), fixture.waiting.cancelled()).await?;
    let second = send(&client, "second room").await?;
    drop(first);
    tokio::time::timeout(Duration::from_secs(2), fixture.cancelled.cancelled()).await?;
    let mut lines = BufReader::new(second).lines();
    let mut events = Vec::new();
    while let Some(line) = lines.next_line().await? {
        let reply: Reply = serde_json::from_str(&line)?;
        events.push(reply.map_err(ProviderError::from)?.0);
    }
    drop(client);
    tokio::time::timeout(Duration::from_secs(2), worker).await???;
    assert_eq!(
        events,
        [
            StreamEvent::ThinkingDelta(StreamThinkingDelta::new("medium")),
            StreamEvent::TextDelta(StreamTextDelta::new("second room")),
            StreamEvent::ToolCall(StreamToolCall::new("call-1", "read")),
            StreamEvent::Done(StreamDone::default()),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_connections_wait_for_their_own_worker_socket() -> crate::Result<()> {
    let (client, control) = UnixStream::pair()?;
    let worker = async {
        let mut first = channel::accept(&control)
            .await?
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        let mut second = channel::accept(&control)
            .await?
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        second.write_u8(channel::READY).await?;
        second.write_u8(2).await?;
        first.write_u8(channel::READY).await?;
        first.write_u8(1).await?;
        Ok::<_, io::Error>(())
    };
    let client_side = async {
        let (mut a, mut b) = tokio::try_join!(channel::open(&client), channel::open(&client))?;
        let mut markers = [a.read_u8().await?, b.read_u8().await?];
        markers.sort_unstable();
        assert_eq!(markers, [1, 2]);
        Ok::<_, io::Error>(())
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::try_join!(worker, client_side)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn worker_exit_while_accepting_a_request_wakes_the_client() -> crate::Result<()> {
    let (client, control) = UnixStream::pair()?;
    let opening = tokio::spawn(async move { channel::open(&client).await });
    let _request = channel::accept(&control)
        .await?
        .ok_or("missing request socket")?;
    drop(control);
    let result = tokio::time::timeout(Duration::from_secs(2), opening).await??;
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::BrokenPipe));
    Ok(())
}

#[test]
fn wire_preserves_screenshot_pixels_and_the_originating_call() -> crate::Result<()> {
    use roomkit_ai::{AiContentPart, AiImagePart, AiMessageContent, AiToolResultPart};
    let uri = "data:image/png;base64,AQID";
    let tool = AiToolResultPart::new(
        "capture-1",
        "inspect",
        serde_json::json!([
            {"type":"text","text":"Window"},
            {"type":"image","url":uri}
        ]),
    );
    let context = AiContext {
        messages: vec![AiMessage::new(
            AiRole::Tool,
            AiMessageContent::Parts(vec![AiContentPart::ToolResult(tool)]),
        )],
        ..Default::default()
    };
    let parsed = AiContext::read(wire::request(&context)?)?;
    let AiMessageContent::Parts(parts) = &parsed.messages[0].content else {
        return Err("missing parts".into());
    };
    let [AiContentPart::ToolResult(result)] = parts.as_slice() else {
        return Err("missing screenshot".into());
    };
    assert_eq!(result.tool_call_id, "capture-1");
    assert_eq!(
        result.split_for_message(),
        ("Window".into(), vec![AiImagePart::new(uri)])
    );
    Ok(())
}

#[test]
fn wire_preserves_native_tool_results_and_typed_schema_errors() -> crate::Result<()> {
    use roomkit_ai::{
        AiContentPart, AiMessageContent, AiToolResultPart, ResponseSchemaError,
        ResponseSchemaErrorOptions, ResponseSchemaFailure,
    };
    use std::error::Error;

    let tool = AiToolResultPart::new("id", "read", serde_json::json!({"lines": [1, 2]}));
    let expected = tool.split_for_message().0;
    let context = AiContext {
        messages: vec![AiMessage::new(
            AiRole::Tool,
            AiMessageContent::Parts(vec![AiContentPart::ToolResult(tool)]),
        )],
        ..Default::default()
    };
    let parsed = AiContext::read(wire::request(&context)?)?;
    let AiMessageContent::Parts(parts) = &parsed.messages[0].content else {
        return Err("lost tool result".into());
    };
    let [AiContentPart::ToolResult(tool)] = parts.as_slice() else {
        return Err("lost tool result".into());
    };
    assert_eq!(tool.split_for_message().0, expected);

    let error = ResponseSchemaError::new(
        "output truncated",
        ResponseSchemaFailure::Truncated,
        ResponseSchemaErrorOptions {
            provider: "uzu".into(),
        },
    );
    let reply: Reply = Err(wire::Failure::from(ProviderError::from(error.clone())));
    let parsed: Reply = serde_json::from_slice(&serde_json::to_vec(&reply)?)?;
    let failure = parsed.err().ok_or("lost provider failure")?;
    let received = ProviderError::from(failure);
    assert_eq!(
        received.source().and_then(|e| e.downcast_ref()),
        Some(&error)
    );
    Ok(())
}
