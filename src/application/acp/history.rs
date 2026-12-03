//! Replay durable conversation rows through the same ACP display as live turns.

use super::{acp, display, failed};
use crate::application::Application;
use acp::v1::schema::*;
use roomkit::model::{
    ChannelId, ChannelType, EventContent, EventType, RoomContext, RoomEvent, ToolCallContent,
    ToolCallOutcome, ToolCallStatus as StoredStatus,
};
use roomkit::{GetRoomOptions, GetTimelineOptions, ListBindingsOptions};
use roomkit_tui::protocol as host;
use serde_json::Value;
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

pub(super) async fn replay(
    app: &Application,
    stop: &CancellationToken,
    mut send: impl FnMut(SessionUpdate) -> acp::Result<()>,
) -> acp::Result<()> {
    let room = &app.view.room;
    let mut context = RoomContext::new(
        app.kit
            .get_room(room, GetRoomOptions::default())
            .await
            .map_err(failed)?,
    );
    context.bindings = app
        .kit
        .list_bindings(room, ListBindingsOptions::default())
        .await
        .map_err(failed)?;
    // The terminal snapshot contains only the newest 500 rows. Read the
    // timeline itself in bounded pages, in commit order, up to load time.
    let last = app
        .kit
        .get_timeline(
            room,
            GetTimelineOptions {
                limit: 1,
                newest_first: true,
                ..Default::default()
            },
        )
        .await
        .map_err(failed)?;
    let Some(end) = last.first().map(|row| row.index) else {
        return Ok(());
    };
    let mut after = None;
    let mut tools = BTreeSet::new();
    loop {
        if stop.is_cancelled() {
            return Err(failed("Connection closed during history replay"));
        }
        context.recent_events = app
            .kit
            .get_timeline(
                room,
                GetTimelineOptions {
                    limit: 128,
                    after_index: after,
                    ..Default::default()
                },
            )
            .await
            .map_err(failed)?;
        let Some(index) = context.recent_events.last().map(|row| row.index) else {
            break;
        };
        for row in roomkit::visible_events(&context, app.channel.id()) {
            if row.index <= end
                && let Some(update) = update(&row, app.channel.id(), &mut tools)
            {
                send(update)?;
            }
        }
        if index >= end {
            break;
        }
        after = Some(index);
    }
    Ok(())
}

fn update(
    row: &RoomEvent,
    terminal: &ChannelId,
    tools: &mut BTreeSet<String>,
) -> Option<SessionUpdate> {
    if let EventContent::ToolCall(call) = &row.content {
        let run = row.responds_to.as_ref().map_or_else(
            || {
                row.correlation_id
                    .clone()
                    .unwrap_or_else(|| row.id.to_string())
            },
            |trigger| format!("{}:{trigger}", row.source.channel_id),
        );
        return Some(display::tool(
            tools,
            &host::RunId::new(run),
            stored_tool(call),
        ));
    }
    if row.r#type != EventType::Message {
        return None;
    }
    let text = roomkit_core::rules::transcoding::text_of(&row.content);
    if text.is_empty() {
        return None;
    }
    let chunk = ContentChunk::new(text.into()).message_id(MessageId::new(row.id.as_str()));
    if row.source.channel_id == *terminal && row.source.participant_id.is_some() {
        Some(SessionUpdate::UserMessageChunk(chunk))
    } else if row.source.channel_type == ChannelType::AI {
        Some(SessionUpdate::AgentMessageChunk(chunk))
    } else {
        None
    }
}

fn stored_tool(call: &ToolCallContent) -> host::ToolCall {
    let state = match (call.status, call.outcome) {
        (StoredStatus::Pending, _) => host::ToolState::Pending,
        (_, Some(ToolCallOutcome::Cancelled)) => host::ToolState::Cancelled,
        (_, Some(ToolCallOutcome::Refused)) if !call.refused_but_ran => host::ToolState::Denied,
        (StoredStatus::Completed, Some(ToolCallOutcome::Served)) => host::ToolState::Succeeded,
        _ => host::ToolState::Failed,
    };
    let text = match &call.result {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        value => value.to_string(),
    };
    let mut tool = host::ToolCall::new(
        call.tool_id.as_str(),
        call.tool_name.clone(),
        Value::Object(call.arguments.clone()),
        state,
    )
    .with_text(text);
    tool.intent.clone_from(&call.intent);
    tool.data = call.structured_content.clone().map(Value::Object);
    tool
}

#[cfg(test)]
mod tests;
