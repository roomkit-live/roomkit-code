//! One background title request at a time per owned conversation.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use roomkit::RoomKit;
use roomkit::model::{EventContent, RoomId};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::{Event, OperationId};
use roomkit_tui_engine::conversations::ConversationTitles;
use roomkit_tui_engine::{SessionConfig, TurnOutcome};
use tokio::sync::watch;

use super::names;
use crate::{profiles::Profiles, storage::SessionLeases, sync::lock};

mod generate;

type Kit = RoomKit<SqliteStore>;
pub(crate) struct Titles {
    enabled: bool,
    workspace: PathBuf,
    pub(super) shared: Arc<ConversationTitles<SqliteStore>>,
}

impl Titles {
    pub fn new(kit: Kit, enabled: bool, workspace: PathBuf, changes: watch::Sender<()>) -> Self {
        Self {
            enabled,
            workspace,
            shared: Arc::new(ConversationTitles::new(
                kit,
                names::KEY,
                Duration::from_secs(45),
                changes,
            )),
        }
    }

    pub fn generating(&self, room: &RoomId) -> bool {
        self.shared.generating(room)
    }
    pub fn forget(&self, room: &RoomId) {
        self.shared.forget(room)
    }
    pub async fn close(&self) {
        self.shared.close().await;
    }

    pub fn event(&self, room: &RoomId) -> Option<Event> {
        self.shared.cached(room).map(|name| Event::TitleChanged {
            conversation: room.as_str().into(),
            title: super::title(&self.workspace, room, Some(&name)),
        })
    }
}

/// What each operation under way wrote, which may name its conversation.
#[derive(Default)]
struct Inputs(Mutex<HashMap<(RoomId, OperationId), String>>);

impl Inputs {
    /// Keeps `text` as what `operation` wrote in `room`, unless an
    /// operation under way there already wrote something: a message
    /// written while a turn works adds to that turn's request and ends
    /// first, and the conversation is named from the request's own words.
    fn keep(&self, room: &RoomId, operation: &OperationId, text: String) {
        let mut inputs = lock(&self.0);
        if inputs.keys().all(|(held, _)| held != room) {
            inputs.insert((room.clone(), operation.clone()), text);
        }
    }

    /// What `operation` wrote in `room`, taken.
    fn take(&self, room: &RoomId, operation: &OperationId) -> Option<String> {
        lock(&self.0).remove(&(room.clone(), operation.clone()))
    }
}

/// Match accepted user inputs with the outcome of their own operation. Synthetic
/// answers and private worker conversations never supply a title prompt.
pub(crate) struct TitleJobs {
    titles: Arc<Titles>,
    profiles: Arc<Profiles>,
    leases: Arc<SessionLeases>,
    inputs: Inputs,
}

impl TitleJobs {
    pub fn new(titles: Arc<Titles>, profiles: Arc<Profiles>, leases: Arc<SessionLeases>) -> Self {
        Self {
            titles,
            profiles,
            leases,
            inputs: Inputs::default(),
        }
    }

    pub fn admitted(&self, view: &SessionConfig, operation: &OperationId, content: &EventContent) {
        if !self.titles.enabled
            || !self.leases.owns(view.room.as_str())
            || view.group.is_some()
            || self.titles.shared.cached(&view.room).is_some()
        {
            return;
        }
        if let Some(text) = generate::topic(content) {
            self.inputs.keep(&view.room, operation, text);
        }
    }

    pub async fn finished(
        &self,
        view: &SessionConfig,
        operation: &OperationId,
        outcome: TurnOutcome,
    ) {
        let text = self.inputs.take(&view.room, operation);
        let (Some(text), TurnOutcome::Completed) = (text, outcome) else {
            return;
        };
        // Snapshot the model before this turn releases the conversation to /model or /agent.
        match self.titles.shared.has_title(&view.room).await {
            Ok(false) => {}
            Ok(true) => return,
            Err(error) => {
                record_failure(&self.profiles, &view.room, &error.to_string());
                return;
            }
        }
        match self
            .profiles
            .title_provider(view.room.as_str(), view.agent.as_str())
            .await
        {
            Ok((provider, max_tokens)) => {
                let profiles = Arc::clone(&self.profiles);
                self.titles.shared.suggest(
                    view.room.clone(),
                    async move {
                        roomkit_tui_engine::conversations::generate_title(
                            &provider,
                            generate::INSTRUCTIONS,
                            max_tokens,
                            text,
                        )
                        .await
                    },
                    move |room, error| record_failure(&profiles, room, &error.to_string()),
                );
            }
            Err(_) => record_failure(&self.profiles, &view.room, "Title model unavailable"),
        }
    }
}

// All reasons are generated locally. Neither source text nor provider error bodies enter diagnostics.
fn record_failure(profiles: &Profiles, room: &RoomId, reason: &str) {
    profiles.diagnostics.record(
        "session_title_failed",
        serde_json::json!({"room":room, "reason":reason}),
        None,
    );
}

#[cfg(test)]
mod tests {
    #![expect(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    /// A message written while a turn works ends before that turn does: it
    /// does not name the conversation in place of the turn's own request.
    #[test]
    fn a_message_written_during_a_turn_does_not_name_its_conversation() {
        let inputs = Inputs::default();
        let room = RoomId::new("main").unwrap();
        let other = RoomId::new("other").unwrap();
        let (first, second) = (OperationId::new("first"), OperationId::new("second"));
        inputs.keep(&room, &first, "Refactor the session leases".into());
        inputs.keep(&room, &second, "and run the tests afterwards".into());
        inputs.keep(&other, &second, "Another conversation".into());
        assert_eq!(inputs.take(&room, &second), None);
        assert_eq!(
            inputs.take(&room, &first).as_deref(),
            Some("Refactor the session leases")
        );
        assert_eq!(
            inputs.take(&other, &second).as_deref(),
            Some("Another conversation")
        );
        // Once the turn ended, the next message is a request of its own.
        inputs.keep(&room, &second, "Then document them".into());
        assert_eq!(
            inputs.take(&room, &second).as_deref(),
            Some("Then document them")
        );
    }
}
