//! Load earlier pages without interrupting a live turn or replacing its snapshot.
use crate::application::Application;
use roomkit::{RoomKit, model::RoomId};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::{TimelinePage, TimelineReader};
use roomkit_tui_engine::ConversationChannel;
use std::sync::{Arc, mpsc};

struct Reader {
    runtime: tokio::runtime::Handle,
    kit: RoomKit<SqliteStore>,
    channel: ConversationChannel,
    organization: Option<String>,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineReader").finish_non_exhaustive()
    }
}

pub(crate) fn for_app(app: &Application) -> Arc<dyn TimelineReader> {
    Arc::new(Reader {
        runtime: tokio::runtime::Handle::current(),
        kit: app.kit.clone(),
        channel: app.channel.clone(),
        organization: app.view.organization.clone(),
    })
}

impl TimelineReader for Reader {
    fn earlier(
        &self,
        conversation: &str,
        before: u64,
    ) -> mpsc::Receiver<Result<TimelinePage, String>> {
        let (tx, rx) = mpsc::sync_channel(1);
        let Ok(room) = RoomId::new(conversation) else {
            let _ = tx.send(Err("Invalid conversation identity".into()));
            return rx;
        };
        let kit = self.kit.clone();
        let channel = self.channel.clone();
        let organization = self.organization.clone();
        self.runtime.spawn(async move {
            let mut page =
                roomkit_tui_engine::earlier_page(&kit, &channel, &room, organization, before)
                    .await
                    .map_err(|_| "Could not load older messages.".to_string());
            if let Ok(page) = &mut page {
                crate::voice::restore_earlier(&kit, &room, &mut page.items).await;
            }
            let _ = tx.send(page);
        });
        rx
    }
}
