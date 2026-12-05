//! A confirmation owns the target lease. Dropping it cancels the operation.
use super::{HistoryRemoval, RemovalTicket};
use crate::{application::Application, sessions::Sessions};
use roomkit::model::{Access, Room, RoomId, RoomStatus};
use roomkit::{ConversationStore, GetRoomOptions, ListBindingsOptions};
use roomkit_tui::SessionObserver;
use roomkit_tui_engine::ConversationChannel;
use std::{
    path::Path,
    sync::{Arc, mpsc},
};
use tokio::sync::oneshot;

struct Project {
    sessions: Sessions,
    channel: ConversationChannel,
    observer: SessionObserver,
    organization: Option<String>,
}

pub(crate) fn for_app(
    app: &Application,
    workspace: &Path,
    observer: SessionObserver,
) -> HistoryRemoval {
    let project = Arc::new(Project {
        sessions: app.router(workspace),
        channel: app.channel.clone(),
        observer,
        organization: app.view.organization.clone(),
    });
    let runtime = tokio::runtime::Handle::current();
    Box::new(move |id| -> RemovalTicket {
        let (confirm, decision) = oneshot::channel();
        let (done, result) = mpsc::sync_channel(1);
        let project = project.clone();
        let id = id.to_owned();
        runtime.spawn(async move {
            let _ = done.send(project.remove(&id, decision).await);
        });
        (
            Box::new(move || {
                let _ = confirm.send(());
            }),
            result,
        )
    })
}

impl Project {
    async fn remove(&self, id: &str, decision: oneshot::Receiver<()>) -> Result<(), String> {
        if !crate::config::valid_session_name(id) {
            return Err("Invalid conversation ID".into());
        }
        let room = RoomId::new(id).map_err(|_| "Invalid conversation ID")?;
        let claim = self
            .sessions
            .services
            .sessions
            .claim_removal(id)
            .map_err(|_| "Could not check conversation ownership")?
            .ok_or(crate::storage::SESSION_BUSY)?;
        let original = self.writable(&room).await?;
        self.check_idle(&room).await?;
        if decision.await.is_err() {
            return Ok(());
        }
        let shown = self
            .observer
            .latest()
            .ok_or("No active desktop conversation")?;
        if self
            .sessions
            .profiles
            .resources
            .tasks
            .root_of(shown.conversation.as_str())
            == id
        {
            return Err("Open another conversation before deleting this one".into());
        }
        let messages = &self.sessions.profiles.resources.messages;
        let listening = messages.suspend_inbox(&room).await;
        let result = self.erase(&original).await;
        if result.is_ok() {
            self.sessions
                .profiles
                .resources
                .computer
                .forget(|(r, _)| r == id);
            messages.forget_inbox(&room);
            self.sessions.services.titles.forget(&room);
            self.sessions.services.sessions.removed(claim);
        } else if listening {
            messages.listen(
                &room,
                &self.sessions.services.sessions,
                self.sessions.profiles.diagnostics.clone(),
            );
        }
        result
    }

    async fn erase(&self, original: &Room) -> Result<(), String> {
        let profiles = &self.sessions.profiles;
        let compaction = profiles
            .resources
            .compactions
            .removal(original.id.as_str())
            .await?;
        let current = self.writable(&original.id).await?;
        if current.created_at != original.created_at
            || current.latest_index != original.latest_index
        {
            return Err("The conversation changed. Review it before deleting it.".into());
        }
        self.check_idle(&original.id).await?;
        // Leave the row available for a retry until its private files are gone.
        crate::sessions::artifacts::erase(profiles, &original.id, &compaction).await?;
        if !self
            .sessions
            .kit
            .store()
            .delete_room(&original.id)
            .await
            .map_err(|_| "Could not delete this conversation")?
        {
            return Err("This conversation no longer exists".into());
        }
        Ok(())
    }

    async fn writable(&self, id: &RoomId) -> Result<Room, String> {
        let kit = &self.sessions.kit;
        let room = kit
            .get_room(
                id,
                GetRoomOptions {
                    organization_id: self.organization.clone(),
                },
            )
            .await
            .map_err(|_| "Conversation unavailable in this project")?;
        if room.organization_id != self.organization
            || room.status != RoomStatus::Active
            || room.metadata.contains_key("parent_room_id")
        {
            return Err("Only project conversations can be deleted here".into());
        }
        let bindings = kit
            .list_bindings(
                id,
                ListBindingsOptions {
                    organization_id: self.organization.clone(),
                },
            )
            .await
            .map_err(|_| "Could not check conversation access")?;
        if !bindings
            .iter()
            .any(|b| b.channel_id == self.sessions.channel && b.access == Access::ReadWrite)
        {
            return Err("Write access to this conversation is required".into());
        }
        Ok(room)
    }

    async fn check_idle(&self, room: &RoomId) -> Result<(), String> {
        let resources = &self.sessions.profiles.resources;
        if resources.messages.is_group_endpoint(room) {
            return Err(
                "Close the session group connection before deleting its conversation.".into(),
            );
        }
        if resources.compactions.compacting(room.as_str())
            || self.channel.is_busy(room)
            || self.sessions.services.titles.generating(room)
            || resources
                .tasks
                .family(room.as_str())
                .iter()
                .any(|(_, t)| t.running())
            || self
                .sessions
                .profiles
                .processes
                .running_in(room.as_str())
                .await
        {
            return Err(
                "This conversation is still working. Wait for it to finish before deleting it."
                    .into(),
            );
        }
        Ok(())
    }
}
