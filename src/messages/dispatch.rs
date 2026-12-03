//! Durable admission receipts for local and group mail in each room.
use super::{
    delivery::{Posts, after_post},
    network::Network,
    record::{Kind, Mail},
};
use roomkit::model::{ChannelId, EventStatus, RoomEvent, TextContent};
use roomkit::{ConversationStore, PostOptions};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

use super::Kit;
const LEGACY_RECEIPT: &str = "roomkit_code:session_mail_dispatch:v1";

// An offline launch can handle local mail while an older remote handover
// remains pending. Neither delivery may replace the other's steering receipt.
fn receipt_key(event: &RoomEvent) -> &'static str {
    if event
        .metadata
        .get(super::record::STREAM)
        .and_then(|value| value.get("remote"))
        .is_some_and(|v| !v.is_null())
    {
        "roomkit_code:session_mail_dispatch:remote:v1"
    } else {
        "roomkit_code:session_mail_dispatch:local:v1"
    }
}

#[derive(Serialize, Deserialize)]
pub(super) enum Checkpoint {
    Steering,
    Delivered,
    Post(PendingPost),
}

impl Checkpoint {
    pub(super) async fn save(&self, kit: &Kit, event: &RoomEvent) -> crate::Result<()> {
        let state = [
            ("id".into(), json!(event.id)),
            ("dispatch".into(), serde_json::to_value(self)?),
        ];
        kit.store()
            .set_private_state(
                &event.room_id,
                receipt_key(event),
                Some(state.into_iter().collect()),
            )
            .await?;
        Ok(())
    }

    /// Once the steering outcome is known, retain it in memory while storage
    /// recovers. Reading the older claim back would make a known outcome ambiguous.
    pub(super) async fn save_known(
        &self,
        kit: &Kit,
        event: &RoomEvent,
        diagnostics: &crate::diagnostics::Diagnostics,
    ) {
        while let Err(error) = self.save(kit, event).await {
            super::receiver::report_unavailable(diagnostics, error.as_ref()).await;
        }
    }

    pub(super) async fn read(kit: &Kit, event: &RoomEvent) -> crate::Result<Option<Self>> {
        let store = kit.store();
        let state = match store
            .get_private_state(&event.room_id, receipt_key(event))
            .await?
        {
            Some(state) => Some(state),
            None => {
                store
                    .get_private_state(&event.room_id, LEGACY_RECEIPT)
                    .await?
            }
        };
        let Some(mut state) =
            state.filter(|s| s.get("id").and_then(|id| id.as_str()) == Some(event.id.as_str()))
        else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_value(
            state.remove("dispatch").ok_or("Invalid inbox receipt")?,
        )?))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PendingPost {
    pub text: String,
    pub agent: ChannelId,
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor_target: Option<serde_json::Value>,
}

impl PendingPost {
    /// Release the inbox as soon as the engine has recorded the addressed post;
    /// waiting for the model to finish here would prevent steering that turn.
    pub(super) async fn admit(
        self,
        kit: &Kit,
        net: Option<&Network>,
        event: RoomEvent,
        mail: Mail,
        posts: &mut Posts,
    ) -> crate::Result<()> {
        let room = mail.destination(&event.room_id).clone();
        let key = format!("dispatch-{}", event.id);
        let host = ChannelId::host();
        let store = kit.store();
        let recorded = || store.get_event_by_idempotency_key(&room, &key, Some(&host));
        if recorded().await?.is_some() {
            return Ok(());
        }
        if !super::writable(kit, &room, self.organization.clone()).await? {
            return after_post(net, kit, &event, &mail, true).await;
        }
        while let Some(result) = posts.try_join_next() {
            result??;
        }
        if overloaded(net, kit, &event, &mail, posts).await? {
            return Ok(());
        }
        let options = PostOptions {
            metadata: self
                .executor_target
                .map(|target| [("executor_target".into(), target)].into_iter().collect())
                .unwrap_or_default(),
            organization_id: self.organization,
            addressed_to: vec![self.agent],
            idempotency_key: Some(key.clone()),
            ..Default::default()
        };
        let destination = room.clone();
        let owner = kit.clone();
        let network = net.cloned();
        let (admitted, mut result) = tokio::sync::oneshot::channel::<crate::Result<()>>();
        let (post_key, source) = (key.clone(), host.clone());
        posts.spawn(async move {
            match owner
                .post(&destination, TextContent::new(self.text), options)
                .await
            {
                Ok(posted) => {
                    let _ = admitted.send(Ok(()));
                    after_post(
                        network.as_ref(),
                        &owner,
                        &event,
                        &mail,
                        posted.status == EventStatus::Blocked,
                    )
                    .await
                }
                Err(
                    roomkit::RoomKitError::NoRecipient { .. }
                    | roomkit::RoomKitError::ChannelNotRegistered { .. }
                    | roomkit::RoomKitError::ChannelNotFound { .. }
                    | roomkit::RoomKitError::RoomNotFound(_)
                    | roomkit::RoomKitError::RoomClosed { .. },
                ) => {
                    let outcome = after_post(network.as_ref(), &owner, &event, &mail, true).await;
                    admitted.send(outcome).err().unwrap_or(Ok(()))
                }
                Err(error) => {
                    // Once the durable post released the reader, the task
                    // owns its error. Before admission the reader can retry.
                    if owner
                        .store()
                        .get_event_by_idempotency_key(&destination, &post_key, Some(&source))
                        .await?
                        .is_some()
                    {
                        let _ = admitted.send(Ok(()));
                        if matches!(mail.kind, Kind::Message | Kind::ToSession { .. })
                            && (mail.remote.is_some()
                                || !super::delivery::has_local_reply(&owner, &event).await?)
                        {
                            super::delivery::notice(
                                network.as_ref(),
                                &owner,
                                &event,
                                &mail,
                                "The receiving turn failed before a reply could be confirmed.",
                            )
                            .await?;
                        }
                        Err(error.into())
                    } else {
                        admitted.send(Err(error.into())).err().unwrap_or(Ok(()))
                    }
                }
            }
        });
        loop {
            tokio::select! {
                status = &mut result => return status?,
                () = tokio::time::sleep(Duration::from_millis(50)) => {
                    if recorded().await?.is_some() { return Ok(()) }
                }
            }
        }
    }
}

/// Steering and receiving a human-addressed reply need no new turn. Reserve
/// additional slots for agent-addressed results, so questions waiting on
/// their peers cannot exhaust all the capacity for replies.
async fn overloaded(
    net: Option<&Network>,
    kit: &Kit,
    event: &RoomEvent,
    mail: &Mail,
    posts: &mut Posts,
) -> crate::Result<bool> {
    const MAX_QUESTIONS: usize = 16;
    if posts.len() < MAX_QUESTIONS {
        return Ok(false);
    }
    if matches!(mail.kind, Kind::Message | Kind::ToSession { .. }) {
        super::delivery::notice(
            net,
            kit,
            event,
            mail,
            "The receiving session is busy. Please send this question again later.",
        )
        .await?;
        return Ok(true);
    }
    // Beyond the reserved response capacity, apply backpressure only to
    // a result that actually needs another model turn. Keep its cursor pending.
    if posts.len() >= MAX_QUESTIONS * 2
        && let Some(result) = posts.join_next().await
    {
        result??;
    }
    Ok(false)
}
