//! A load replays even the rows older than the terminal's snapshot.
#![expect(clippy::unwrap_used, reason = "A fixture failure must fail the test")]

use super::*;
use crate::config::{Cli, Settings};
use clap::Parser;
use roomkit::ConversationStore;
use roomkit::model::{EventSource, EventStatus, TextContent, Visibility};

#[tokio::test]
async fn replays_the_entire_visible_history_in_commit_order() {
    let root = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from([
        "roomkit-code",
        root.path().to_str().unwrap(),
        "--local",
        "--base-url",
        "http://127.0.0.1:9/v1",
        "--model",
        "fixture",
        "--state-dir",
        root.path().to_str().unwrap(),
    ]);
    let settings = Settings::load(&cli).unwrap();
    let app = Application::open(&settings, String::new()).await.unwrap();
    let room = &app.view.room;
    let source = EventSource::new(app.view.agent.clone(), ChannelType::AI);
    let mut expected = Vec::new();
    for number in 0..520 {
        let text = format!("Stored message {number}");
        let mut row = RoomEvent::new(room.clone(), source.clone(), TextContent::new(&text));
        row.status = EventStatus::Delivered;
        match number % 97 {
            2 => row.visibility = Visibility::Internal,
            3 => row.status = EventStatus::Blocked,
            4 => row.r#type = EventType::System,
            _ => expected.push(text),
        }
        app.kit
            .store()
            .commit_event(room, row, Default::default())
            .await
            .unwrap();
    }
    let mut seen = Vec::new();
    replay(&app, &CancellationToken::new(), |update| {
        if let SessionUpdate::AgentMessageChunk(chunk) = update
            && let ContentBlock::Text(text) = chunk.content
        {
            seen.push(text.text);
        }
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(seen, expected);
    app.close().await.unwrap();
}
