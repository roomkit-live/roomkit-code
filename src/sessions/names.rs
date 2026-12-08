//! A conversation's display name, kept in its room's private state. The ID
//! stays the conversation's identity: `/resume ID`, `--session` and the
//! resume command at exit use it.

use roomkit::RoomKit;
use roomkit::model::RoomId;
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::Event;
pub(crate) use roomkit_tui_engine::conversations::reorders_text as reorders;
use roomkit_tui_engine::conversations::{TitleError, parse_title, read_title};
use roomkit_tui_engine::{CommandResult, SessionConfig};

use super::{Sessions, rooms::empty, title};

pub(super) const KEY: &str = "roomkit_code:name";

/// The name given to `room`, if any. A store error, or a stored name this
/// version would refuse, reads as no name: the session opens under its ID.
pub(crate) async fn name(kit: &RoomKit<SqliteStore>, room: &RoomId) -> Option<String> {
    read_title(kit.store(), room, KEY).await.ok().flatten()
}

impl Sessions {
    /// `/rename`: name this conversation, also while a response runs: the
    /// view renames it in place. An empty one has nothing to name yet: it is
    /// reused as the next draft and by `/new`.
    pub(super) async fn rename(
        &self,
        current: SessionConfig,
        arguments: &str,
    ) -> Result<CommandResult, String> {
        let name = parse_title(arguments).map_err(|error| match error {
            TitleError::Empty => "Use /rename <name>".to_owned(),
            other => other.to_string(),
        })?;
        // A task's room belongs to its conversation, the one /resume lists.
        let root = self.profiles.resources.tasks.root_of(current.room.as_str());
        let room = RoomId::new(&root).map_err(|_| "This conversation cannot be named")?;
        if empty(&self.kit, &room)
            .await
            .map_err(|_| "Could not inspect the current session".to_string())?
        {
            return Err("Send a first message before naming this conversation".into());
        }
        self.services
            .titles
            .shared
            .rename(&room, &name)
            .await
            .map_err(|error| error.to_string())?;
        let conversation = current.room.as_str().into();
        Ok(CommandResult::Events(vec![if room == current.room {
            Event::TitleChanged {
                conversation,
                title: title(&self.workspace, &room, Some(&name)),
            }
        } else {
            Event::Notice {
                error: false,
                conversation,
                text: format!("Conversation renamed: {name}"),
            }
        }]))
    }
}
