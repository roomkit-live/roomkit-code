//! Content and tool identities as seen by the ACP client.

use super::{acp, invalid};
use acp::v1::schema::*;
use roomkit_tui::protocol::{self as host, RunId, ToolState};
use std::collections::BTreeSet;

pub(super) fn prompt(blocks: Vec<ContentBlock>) -> acp::Result<String> {
    let mut parts = Vec::new();
    for block in blocks {
        parts.push(match block {
            ContentBlock::Text(value) => value.text,
            ContentBlock::ResourceLink(link) => format!("{} ({})", link.name, link.uri),
            _ => {
                return Err(invalid(
                    "Supported prompt content is text and resource_link",
                ));
            }
        });
    }
    let text = parts.join("\n");
    if text.trim().is_empty() || text.len() > host::limits::MAX_TEXT_BYTES {
        return Err(invalid(
            "The prompt is empty or exceeds the Code message limit",
        ));
    }
    Ok(text)
}

pub(super) fn text_chunk(id: &host::MessageId, text: String) -> SessionUpdate {
    SessionUpdate::AgentMessageChunk(
        ContentChunk::new(text.into()).message_id(MessageId::new(id.as_str())),
    )
}

fn call_id(run: &RunId, call: &str) -> String {
    format!("{}:{}:{call}", run.as_str().len(), run.as_str())
}

pub(super) fn tool(
    seen: &mut BTreeSet<String>,
    run: &RunId,
    call: host::ToolCall,
) -> SessionUpdate {
    let id = call_id(run, call.id.as_str());
    let first = seen.insert(id.clone());
    let status = match call.state {
        ToolState::Running => ToolCallStatus::InProgress,
        ToolState::Succeeded => ToolCallStatus::Completed,
        ToolState::Denied | ToolState::Cancelled | ToolState::Failed => ToolCallStatus::Failed,
        _ => ToolCallStatus::Pending,
    };
    let title = crate::tool_views::plain_label(&call);
    let mut tool = ToolCall::new(id, title)
        .name(call.name)
        .status(status)
        .raw_input(call.arguments)
        .raw_output(call.data);
    if !call.text.is_empty() {
        tool = tool.content(vec![ToolCallContent::from(call.text)]);
    }
    if first {
        SessionUpdate::ToolCall(tool)
    } else {
        SessionUpdate::ToolCallUpdate(tool.into())
    }
}

pub(super) fn permission(
    session: &SessionId,
    review: &host::Permission,
) -> acp::Result<RequestPermissionRequest> {
    let (detail, encoded) = review
        .detail
        .rsplit_once(crate::permissions::CALL_ID_SUFFIX)
        .ok_or_else(|| super::failed("Missing tool identity for permission"))?;
    let call: String = serde_json::from_str(encoded).map_err(super::failed)?;
    let fields = ToolCallUpdateFields::new()
        .title(review.title.clone())
        .status(ToolCallStatus::Pending)
        .content(vec![ToolCallContent::from(detail.to_owned())]);
    Ok(RequestPermissionRequest::new(
        session.clone(),
        ToolCallUpdate::new(call_id(&review.run, &call), fields),
        vec![
            PermissionOption::new("allow", "Allow once", PermissionOptionKind::AllowOnce),
            PermissionOption::new("deny", "Deny", PermissionOptionKind::RejectOnce),
        ],
    ))
}
