//! Private data stored outside a room's SQLite history.
use crate::{compaction::Removal, profiles::Profiles};
use roomkit::model::RoomId;

/// The caller holds the room's lease and compaction reservation through
/// the matching SQLite deletion or creation.
pub(crate) fn erase(
    profiles: &Profiles,
    room: &RoomId,
    compaction: &Removal<'_>,
) -> Result<(), &'static str> {
    crate::sync::blocking(|| {
        profiles
            .images
            .erase(room)
            .map_err(|_| "Could not remove the conversation's attachments")?;
        profiles
            .resources
            .plans
            .erase(room.as_str())
            .map_err(|_| "Could not remove the conversation's plans")?;
        compaction
            .erase()
            .map_err(|_| "Could not remove the conversation's saved summaries")
    })
}
