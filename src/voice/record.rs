//! Record a finished utterance in the same room without asking a coding agent to act.
use roomkit::model::{InboundMessage, TextContent};
use roomkit_tui::protocol::{Event, Item, Message, OperationId, RowPosition};
use roomkit_tui_engine::{CommandResult, SessionConfig};

use crate::sessions::Sessions;

pub(crate) async fn record(
    sessions: &Sessions,
    view: &SessionConfig,
    operation: &OperationId,
    text: &str,
) -> Result<CommandResult, String> {
    // A coding model is only needed if the voice agent delegates. Admission
    // hooks and process_inbound still govern the user's message in this room.
    sessions
        .services
        .hooks
        .admit_transcript(view, operation, text)
        .await
        .map_err(|e| e.message)?;
    let mut input = InboundMessage::new(
        sessions.channel.clone(),
        &view.sender,
        TextContent::new(text),
    );
    input.addressed_to = Some(Vec::new());
    input.idempotency_key = Some(
        serde_json::json!([
            view.room.as_str(),
            sessions.channel.as_str(),
            &view.sender,
            operation.as_str()
        ])
        .to_string(),
    );
    let admitted = sessions
        .kit
        .process_inbound(
            input,
            roomkit::ProcessInboundOptions {
                room_id: Some(view.room.clone()),
                organization_id: view.organization.clone(),
                ..Default::default()
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let row = admitted
        .event
        .filter(|_| !admitted.blocked)
        .ok_or("Voice transcript was declined")?;
    let mut message = Message::new(
        row.id.to_string(),
        format!("person:{}", view.sender),
        roomkit_core::rules::transcoding::text_of(&row.content),
    );
    message.position = Some(RowPosition::stored(row.index, None));
    Ok(CommandResult::Events(vec![Event::Item {
        conversation: view.room.as_str().into(),
        item: Item::Message(message),
    }]))
}
