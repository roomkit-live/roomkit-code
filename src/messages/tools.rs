//! Agent-facing session discovery and asynchronous correspondence.
use super::{
    Messages,
    directory::{group_contacts, resolve},
    network::Network,
    record::{Kind, Mail, check_text},
    reply,
    request::origin,
};
use roomkit::model::{Room, RoomId};
use roomkit_ai::{Tool, ToolError};
use roomkit_tools_coding_agent::sessions::{Mailbox, MessageInput};
use serde_json::{Value, json};
use std::sync::Arc;

use super::Kit;

impl Messages {
    pub(crate) fn tools(self: &Arc<Self>, pool_enabled: bool) -> Vec<Arc<dyn Tool>> {
        let Some(context) = self.interactive.get() else {
            return Vec::new();
        };
        roomkit_tools_coding_agent::sessions::tools(
            self.clone(),
            context.group_enabled || pool_enabled,
        )
    }

    async fn sessions(&self, kit: &Kit, room: &roomkit::model::Room) -> Result<Value, ToolError> {
        let mut sessions = if self.pool().is_some() {
            super::delegated::contacts(kit, room)
                .await
                .map_err(|e| ToolError::refused(e.to_string()))?
        } else {
            Vec::new()
        };
        match self.group_sessions(&room.id).await {
            Ok(peers) => sessions.extend(peers),
            Err(error) if sessions.is_empty() => return Err(ToolError::refused(error)),
            Err(error) => return Ok(json!({"sessions":sessions,"group_error":error})),
        }
        Ok(json!({"sessions":sessions}))
    }

    /// The sessions of `room`'s group; none for a conversation that joined
    /// no group. A group this launch could not reach is an error with its
    /// reason, as `send_message` gives it: a list without sessions would
    /// read as a group nobody is in.
    async fn group_sessions(&self, room: &RoomId) -> Result<Vec<Value>, String> {
        let unreachable = std::sync::atomic::Ordering::Acquire;
        let net = match self.group_for(room) {
            Ok(net) => net,
            Err(ToolError::Refused(reason)) if self.network_unavailable.load(unreachable) => {
                return Err(reason);
            }
            Err(_) => return Ok(Vec::new()),
        };
        let peers = group_contacts(net).await?;
        Ok(peers
            .iter()
            .map(|p| json!({"name":p.room,"title":p.name,"to":p.key()}))
            .collect())
    }

    fn group_for(&self, room: &RoomId) -> Result<&Network, ToolError> {
        self.network
            .get()
            .filter(|n| n.room == *room)
            .ok_or_else(|| {
                let unavailable = self
                    .network_unavailable
                    .load(std::sync::atomic::Ordering::Acquire);
                ToolError::refused(if unavailable {
                    "The session group could not be reached when this launch started. \
                 Relaunch once its Redis is reachable"
                } else {
                    "This conversation has not joined a session group"
                })
            })
    }
}

impl Mailbox for Messages {
    type Context = Kit;
    async fn open(&self, room: &Room) -> Result<Kit, ToolError> {
        let kit = self
            .kit()
            .ok_or_else(|| ToolError::refused("Session unavailable"))?;
        if !super::writable(&kit, &room.id, room.organization_id.clone())
            .await
            .map_err(ToolError::refused)?
        {
            return Err(ToolError::refused("The session is read-only"));
        }
        Ok(kit)
    }
    async fn list(&self, kit: &Kit, room: &Room) -> Result<Value, ToolError> {
        self.sessions(kit, room).await
    }
    async fn send(&self, kit: &Kit, room: &Room, input: MessageInput) -> Result<Value, ToolError> {
        send(self, kit, room, input).await
    }
}

async fn send(
    messages: &Messages,
    kit: &Kit,
    room: &roomkit::model::Room,
    input: MessageInput,
) -> Result<Value, ToolError> {
    check_text(&input.text).map_err(ToolError::refused)?;
    // Some providers fill an unused optional string with an empty value.
    let to = input.to.filter(|s| !s.trim().is_empty());
    let reply_to = input.reply_to.filter(|s| !s.trim().is_empty());
    match (to, reply_to) {
        (Some(target), None) => {
            if let Some(task) = target.strip_prefix("task:") {
                let pool = messages.pool().ok_or_else(|| {
                    ToolError::refused("This conversation has no active executor pool")
                })?;
                return pool
                    .send_to_task(kit, room, task, &input.text)
                    .await
                    .map_err(ToolError::refused);
            }
            let child_address = super::is_child_address(room.id.as_str(), &target);
            if child_address || (messages.pool().is_some() && !target.starts_with("peer:")) {
                if messages.pool().is_some()
                    && let Ok(id) = RoomId::new(target.as_str())
                    && let Some(child) = super::delegated::destination(kit, room, &id)
                        .await
                        .map_err(|e| ToolError::refused(e.to_string()))?
                {
                    return super::delegated::send(kit, room, child, input.text).await;
                }
                if child_address || messages.group_for(&room.id).is_err() {
                    return Err(ToolError::refused(
                        "Session unavailable. Choose an exact address from list_sessions.",
                    ));
                }
            }
            initiate(messages.group_for(&room.id)?, kit, &target, input.text).await
        }
        (None, Some(id)) => {
            let (event, mail) = reply::original(kit, &room.id, id).await?;
            let ack = reply::respond(
                messages.network.get(),
                kit,
                &event,
                &mail,
                Kind::Reply(event.id.clone()),
                &input.text,
            )
            .await
            .map_err(|e| ToolError::refused(e.to_string()))?;
            let mut result = json!({"status":"sent","reply_to":event.id});
            if matches!(ack, reply::Acknowledgement::LocalWritePending) {
                result["local_receipt"] = json!("pending");
            }
            Ok(result)
        }
        _ => Err(ToolError::refused("Use exactly one of to or reply_to")),
    }
}

async fn initiate(
    net: &Network,
    kit: &Kit,
    target: &str,
    text: String,
) -> Result<Value, ToolError> {
    let peers = group_contacts(net).await.map_err(ToolError::refused)?;
    let peer = resolve(&peers, target)
        .and_then(|p| p.remote.as_ref())
        .ok_or_else(|| {
            ToolError::refused(
                "Recipient unavailable or ambiguous. Use list_sessions to choose an exact address.",
            )
        })?;
    let (id, request) = origin(&net.room, net.channel.as_str(), peer.as_str(), &text)?;
    let mail = Mail {
        from: net.room.clone(),
        remote: None,
        text,
        kind: Kind::Message,
    };
    net.request(kit, peer, &id, &mail, Some(request))
        .await
        .map_err(|e| ToolError::refused(e.to_string()))?;
    Ok(
        json!({"status":"sent","message_id":id,"to":target,"delivery":"Continue working. An explicit reply arrives asynchronously."}),
    )
}
