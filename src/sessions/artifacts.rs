//! Private data stored outside a room's SQLite history.
use crate::{compaction::Removal, profiles::Profiles};
use roomkit::model::RoomId;

/// The caller holds the room's lease and compaction reservation through
/// the matching SQLite deletion or creation.
pub(crate) async fn erase(
    profiles: &Profiles,
    room: &RoomId,
    compaction: &Removal<'_>,
) -> Result<(), &'static str> {
    let agents = profiles.plan_agents().await;
    crate::sync::blocking(|| {
        profiles
            .resources
            .file_access
            .erase(room.as_str())
            .map_err(|_| "Could not remove the conversation’s scratchpad or folder access")?;
        profiles
            .images
            .erase(room)
            .map_err(|_| "Could not remove the conversation's attachments")?;
        profiles
            .uzu
            .erase_checkpoint(room.as_str())
            .map_err(|_| "Could not remove the conversation's inference cache")?;
        let unidentified = profiles
            .resources
            .plans
            .erase(room.as_str(), &agents)
            .map_err(|_| "Could not remove the conversation's plans")?;
        if unidentified > 0 {
            profiles.diagnostics.record(
                "unidentified_plan_files",
                serde_json::json!({"count":unidentified}),
                None,
            );
        }
        compaction
            .erase()
            .map_err(|_| "Could not remove the conversation's saved summaries")
    })
}
