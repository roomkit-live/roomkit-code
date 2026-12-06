//! Stream events use RoomKit's existing JSON forms. Preserve typed schema
//! failures so the engine can apply the same recovery as for an embedded provider.
use std::error::Error;
use std::io;

use roomkit_ai::{
    AiContentPart, AiContext, AiMessageContent, ProviderError, ProviderErrorOptions,
    ResponseSchemaError, ResponseSchemaErrorOptions, ResponseSchemaFailure, StreamEvent,
    ToolResult,
};
use roomkit_providers_python_forms::{As, Form};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(super) type Reply = Result<As<StreamEvent>, Failure>;

#[derive(Serialize, Deserialize)]
#[serde(remote = "ResponseSchemaFailure")]
enum SchemaReason {
    Unsupported,
    Refusal,
    Truncated,
    InvalidJson,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Failure {
    Schema {
        message: String,
        #[serde(with = "SchemaReason")]
        reason: ResponseSchemaFailure,
    },
    Provider {
        message: String,
        before_request: bool,
        context_overflow: Option<bool>,
        retryable: bool,
        status_code: Option<u16>,
    },
}

impl From<ProviderError> for Failure {
    fn from(error: ProviderError) -> Self {
        if let Some(schema) = error
            .source()
            .and_then(|s| s.downcast_ref::<ResponseSchemaError>())
        {
            return Self::Schema {
                message: error.message.clone(),
                reason: schema.reason,
            };
        }
        Self::Provider {
            message: error.message,
            before_request: error.before_request,
            context_overflow: error.context_overflow,
            retryable: error.retryable,
            status_code: error.status_code,
        }
    }
}

impl From<Failure> for ProviderError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Schema { message, reason } => ResponseSchemaError::new(
                message,
                reason,
                ResponseSchemaErrorOptions {
                    provider: "uzu".into(),
                },
            )
            .into(),
            Failure::Provider {
                message,
                before_request,
                context_overflow,
                retryable,
                status_code,
            } => Self::new(
                message,
                ProviderErrorOptions {
                    provider: "uzu".into(),
                    before_request,
                    context_overflow,
                    retryable,
                    status_code,
                },
            ),
        }
    }
}

/// The standard form represents JSON tool results as strings. Normalize the
/// native provider's text/image interpretation for contexts built outside the tool loop.
pub(super) fn request(ctx: &AiContext) -> Result<serde_json::Value, ProviderError> {
    let error = |message| {
        ProviderError::new(
            message,
            ProviderErrorOptions {
                provider: "uzu".into(),
                ..Default::default()
            },
        )
    };
    if !ctx.temperature.is_finite() {
        return Err(error("temperature must be finite and nonnegative"));
    }
    let mut form = ctx.written();
    // The provider form omits the room snapshot. Only its stable ID is needed by Uzu.
    if let Some(room) = &ctx.room {
        form["metadata"]["uzu_session_id"] = room.room.id.as_str().into();
    }
    for (i, msg) in ctx.messages.iter().enumerate() {
        if let AiMessageContent::Parts(parts) = &msg.content {
            for (j, part) in parts.iter().enumerate() {
                if let AiContentPart::ToolResult(tool) = part
                    && let ToolResult::Json(value) = &tool.result
                {
                    let (text, images) = tool.split_for_message();
                    form["messages"][i]["content"][j]["result"] = if images.is_empty() {
                        text.into()
                    } else {
                        // split_for_message recognized a valid RoomKit array of typed parts.
                        value.clone()
                    };
                }
            }
        }
    }
    Ok(form)
}

// A frame can carry several image attachments alongside the transcript.
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

pub(super) async fn read(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let size = reader
        .take((MAX_FRAME_BYTES + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .await?;
    if size == 0 {
        return Ok(None);
    }
    if size > MAX_FRAME_BYTES || bytes.pop() != Some(b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid or oversized Uzu frame",
        ));
    }
    Ok(Some(bytes))
}

pub(super) async fn write(
    writer: &mut (impl AsyncWrite + Unpin),
    value: &impl Serialize,
) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    if bytes.len() >= MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Uzu frame exceeds its size limit",
        ));
    }
    bytes.push(b'\n');
    writer.write_all(&bytes).await
}
