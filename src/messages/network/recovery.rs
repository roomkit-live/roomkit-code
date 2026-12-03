//! Only unconfirmed responses need reconciliation when a session rejoins.
use super::{Kit, Network};
use crate::messages::{
    Messages,
    record::{Kind, Mail},
    reply::{Acknowledgement, Unreachable},
};
use roomkit::{
    ConversationStore,
    model::{ChannelId, EventId, Metadata, RoomId, RoomStatus},
};

use std::{collections::BTreeSet, time::Duration};
use tokio::sync::OnceCell;

type Directory = OnceCell<Result<Vec<(ChannelId, RoomId)>, &'static str>>;

enum Retry {
    Saved,
    MailboxAbsent,
}

const PENDING: &str = "roomkit_code:pending_session_responses:v1";

impl Network {
    // The caller holds the response lock while changing the room's pending set.
    pub(super) async fn remove_pending(&self, kit: &Kit, id: &str) -> crate::Result<()> {
        let mut entries = self.pending_responses(kit).await?;
        entries.remove(id);
        self.save_pending(kit, entries).await
    }

    pub(super) async fn save_pending(&self, kit: &Kit, entries: Metadata) -> crate::Result<()> {
        kit.store()
            .set_private_state(
                &self.room,
                PENDING,
                (!entries.is_empty()).then_some(entries),
            )
            .await?;
        Ok(())
    }

    pub(in crate::messages) async fn pending_responses(
        &self,
        kit: &Kit,
    ) -> crate::Result<Metadata> {
        Ok(kit
            .store()
            .get_private_state(&self.room, PENDING)
            .await?
            .unwrap_or_default())
    }

    pub(in crate::messages) async fn reconcile(
        &self,
        kit: &Kit,
        messages: &Messages,
        diagnostics: &crate::diagnostics::Diagnostics,
    ) -> crate::Result<()> {
        let mut absent = BTreeSet::new();
        loop {
            let pending = self.pending_responses(kit).await?;
            if !self
                .reconcile_batch(kit, messages, diagnostics, pending, &mut absent)
                .await?
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }

    async fn reconcile_batch(
        &self,
        kit: &Kit,
        messages: &Messages,
        diagnostics: &crate::diagnostics::Diagnostics,
        pending: Metadata,
        absent: &mut BTreeSet<EventId>,
    ) -> crate::Result<bool> {
        absent.retain(|id: &EventId| pending.contains_key(id.as_str()));
        let directory = Directory::new();
        let mut retry = false;
        let mut transient = None;
        for (raw, value) in pending {
            let Ok(id) = EventId::new(&raw) else {
                let _guard = self.responses.lock().await;
                self.remove_pending(kit, &raw).await?;
                continue;
            };
            match self.retry_response(kit, &id, &value, &directory).await {
                Ok(Retry::Saved) => continue,
                Ok(Retry::MailboxAbsent) if absent.insert(id.clone()) => {}
                Ok(Retry::MailboxAbsent) => {
                    self.retire_response(kit, messages, &id).await?;
                    continue;
                }
                Err(error) if error.is::<Unreachable>() => {
                    self.retire_response(kit, messages, &id).await?;
                    continue;
                }
                Err(error) => {
                    absent.remove(&id);
                    transient = Some(error);
                }
            }
            retry = true;
        }
        if let Some(error) = transient {
            diagnostics.record(
                "session_response_retry",
                serde_json::json!({}),
                Some(&error.to_string()),
            );
        }
        Ok(retry)
    }

    async fn retire_response(
        &self,
        kit: &Kit,
        messages: &Messages,
        id: &EventId,
    ) -> crate::Result<()> {
        let _guard = self.responses.lock().await;
        if !self.receipt(kit, id).await?.is_some_and(|r| r.sent) {
            let text = format!(
                "Could not deliver the response to {id}. Its session address has expired or cannot receive replies."
            );
            if let Err(error) = messages.interrupted(kit, &self.room, id, &text).await
                && !error
                    .downcast_ref()
                    .is_some_and(crate::messages::reply::room_gone)
            {
                return Err(error);
            }
        }
        self.remove_pending(kit, id.as_str()).await
    }

    async fn retry_response(
        &self,
        kit: &Kit,
        id: &EventId,
        value: &serde_json::Value,
        directory: &Directory,
    ) -> crate::Result<Retry> {
        if self.already_confirmed(kit, id).await? {
            return Ok(Retry::Saved);
        }
        let room = kit.store().get_room(&self.room).await?.ok_or(Unreachable)?;
        if room.organization_id.is_some()
            || matches!(room.status, RoomStatus::Closed | RoomStatus::Archived)
            || !crate::messages::writable(kit, &self.room, None).await?
        {
            return Err(Unreachable.into());
        }
        let response: Mail = serde_json::from_value(value.clone()).map_err(|_| Unreachable)?;
        if !matches!(&response.kind, Kind::Reply(original) | Kind::Notice(original) if original == id)
        {
            return Err(Unreachable.into());
        }
        let original = kit
            .store()
            .get_event(id)
            .await?
            .and_then(|event| crate::messages::reply::original_mail(&event, &self.room))
            .ok_or(Unreachable)?;
        let route = original.remote.ok_or(Unreachable)?;
        if super::room_of(&route.from).as_ref() != Some(&original.from)
            || !self.owns_endpoint(kit, &response.from, &route.to).await?
        {
            return Err(Unreachable.into());
        }
        // Missing at two successful broker reads gives a disconnected process
        // time to renew its presence. A broker failure never expires an address.
        let peers = directory
            .get_or_init(|| async {
                self.contacts()
                    .await
                    .map_err(|_| "Cannot read the session group directory")
            })
            .await
            .as_ref()
            .map_err(|error| *error)?;
        if !peers.iter().any(|(peer, _)| peer == &route.from) {
            return Ok(Retry::MailboxAbsent);
        }
        match self.reply(kit, &route, &response).await? {
            Acknowledgement::Saved => Ok(Retry::Saved),
            Acknowledgement::LocalWritePending => {
                Err("The peer accepted the response but the local receipt is pending".into())
            }
        }
    }

    async fn already_confirmed(&self, kit: &Kit, id: &EventId) -> crate::Result<bool> {
        let _guard = self.responses.lock().await;
        if self.receipt(kit, id).await?.is_some_and(|r| r.sent) {
            // Confirmation reached disk just before the process stopped.
            self.remove_pending(kit, id.as_str()).await?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::record::Route;
    use roomkit::{RoomKit, RoomKitOptions};
    use roomkit_providers_sqlite::{SqliteStore, SqliteStoreOptions};

    #[tokio::test]
    async fn a_broker_outage_preserves_the_response_to_an_absent_mailbox() -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let diagnostics = crate::diagnostics::Diagnostics::open(dir.path().join("log"), false)?;
        let store = SqliteStore::new(SqliteStoreOptions {
            path: dir.path().join("messages.sqlite3"),
        });
        let kit = RoomKit::new(RoomKitOptions::with_store(store));
        let room = kit.create_room(Default::default()).await?.id;
        let terminal = ChannelId::new(crate::names::TERMINAL)?;
        kit.register_channel(roomkit_tui_engine::ConversationChannel::new(
            terminal.clone(),
        ))?;
        kit.attach_channel(&room, &terminal, Default::default())
            .await?;
        let channel = ChannelId::new(format!("session-mail-{}-{room}", "a".repeat(32)))?;
        let network = Network {
            backend: roomkit_providers_redis::RedisTurnBackend::new(
                Some("redis://127.0.0.1:1"),
                Default::default(),
            )?,
            scope: "test-group".into(),
            room: room.clone(),
            channel: channel.clone(),
            wake: Default::default(),
            retry_responses: Default::default(),
            responses: Default::default(),
            guard: super::super::seal::Guard::new(None, diagnostics),
        };
        let id = EventId::new(format!("session-msg-{}", "0".repeat(64)))?;
        let question = Mail {
            from: RoomId::new("peer")?,
            kind: Kind::Message,
            text: "Question".into(),
            remote: Some(Route {
                from: ChannelId::new(format!("session-mail-{}-peer", "b".repeat(32)))?,
                to: channel,
            }),
        };
        question.write(&kit, &room, id.clone(), None).await?;
        let value = serde_json::json!(Mail {
            from: room.clone(),
            kind: Kind::Reply(id.clone()),
            text: "Answer".into(),
            remote: None
        });
        network
            .save_pending(
                &kit,
                [(id.to_string(), value.clone())].into_iter().collect(),
            )
            .await?;
        let failed = Directory::new_with(Some(Err("Broker unavailable")));
        assert!(
            network
                .retry_response(&kit, &id, &value, &failed)
                .await
                .is_err_and(|e| !e.is::<Unreachable>())
        );
        let listing = Directory::new_with(Some(Ok(Vec::new())));
        assert!(matches!(
            network.retry_response(&kit, &id, &value, &listing).await?,
            Retry::MailboxAbsent
        ));
        assert!(
            network
                .pending_responses(&kit)
                .await?
                .contains_key(id.as_str())
        );
        network
            .retire_response(&kit, &Messages::default(), &id)
            .await?;
        assert!(network.pending_responses(&kit).await?.is_empty());
        assert!(
            kit.store()
                .get_event(&EventId::new(format!("uncertain-{id}"))?)
                .await?
                .is_some()
        );
        kit.close().await?;
        Ok(())
    }
}
