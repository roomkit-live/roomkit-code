//! Address the active delegated turn using RoomKit steering.
use super::Scheduler;
use roomkit::model::{ChannelId, Room, RoomId};
use roomkit::{ConversationStore, RoomKit};
use roomkit_providers_sqlite::SqliteStore;
use serde_json::{Value, json};

impl Scheduler {
    /// Whether a task this launch saw start still runs in `room`. A task
    /// its room marks as running, which none here runs, ended with the
    /// launch that ran it.
    pub(crate) fn runs_task_in(&self, room: &RoomId) -> bool {
        let tasks = self.tasks.upgrade();
        tasks.is_some_and(|tasks| tasks.running_in(room.as_str()).is_some())
    }

    /// The worker the task of `request`'s room was placed on, for a turn
    /// that follows the task's own there. The engine names the previous
    /// turn's executor only while the launch that ran it lives; without
    /// the record, a follow-up after a restart would go to any worker, in
    /// another workspace. A placement in another pool pins nothing: its
    /// worker's name may be another machine's here.
    pub(super) async fn recorded_worker(
        &self,
        request: &roomkit::turns::TurnRequest,
    ) -> crate::Result<Option<String>> {
        let room = &request.context.room;
        let parent = room.metadata.get("parent_room_id");
        let parent = parent.and_then(Value::as_str).map(RoomId::new);
        let (Some(Ok(parent)), Some(tasks)) = (parent, self.tasks.upgrade()) else {
            return Ok(None);
        };
        let Some(kit) = tasks
            .kit()
            .filter(|_| !super::queue::delegated_turn(request))
        else {
            return Ok(None);
        };
        let target = session_placement(&kit, room, &parent).await?;
        if target
            .as_ref()
            .is_some_and(|target| !self.accepts_target(target))
        {
            return Err(
                "This task belongs to another executor pool or has an invalid placement".into(),
            );
        }
        let worker = target.as_ref().and_then(|target| target.get("worker"));
        Ok(worker.and_then(Value::as_str).map(str::to_owned))
    }

    pub(crate) fn delegated_turn(
        &self,
        parent: &RoomId,
        child: &RoomId,
        task: &str,
    ) -> Option<(String, tokio_util::sync::CancellationToken)> {
        let (room, turn, closed) = self.queue.task_turn(parent.as_str(), task)?;
        (room == child.as_str()).then_some((turn, closed))
    }

    pub(crate) async fn send_to_task(
        &self,
        kit: &RoomKit<SqliteStore>,
        caller: &Room,
        task: &str,
        text: &str,
    ) -> Result<Value, String> {
        let (room, turn, _) = self.queue.task_turn(caller.id.as_str(), task)
            .ok_or("No running executor task with that ID is accepting messages in this conversation. Check task_status.")?;
        let content = format!(
            "Follow-up from the delegating conversation. Continue under the task's existing permissions. Return your result through the task.\n{}",
            json!({"message":text})
        );
        let room = RoomId::new(room).map_err(|e| e.to_string())?;
        let agent = ChannelId::new(crate::names::REMOTE_AGENT).map_err(|e| e.to_string())?;
        let to = crate::messages::RunningTurn {
            room: &room,
            agent: &agent,
            turn: Some(turn),
            organization: caller.organization_id.clone(),
        };
        if crate::messages::inject(kit, to, content)
            .await
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err("The worker has no active loop to receive this message".into());
        }
        Ok(
            json!({"status":"sent","to":format!("task:{task}"),"delivery":"The follow-up was accepted by the active task. Its final result returns to this conversation."}),
        )
    }
}

/// Preserve the original worker across owner restarts and pool changes.
pub(crate) async fn session_placement(
    kit: &RoomKit<SqliteStore>,
    child: &Room,
    parent: &RoomId,
) -> crate::Result<Option<Value>> {
    if let Some(target) = child
        .metadata
        .get("task_context")
        .and_then(|c| c.get("executor_target"))
    {
        return Ok(Some(target.clone()));
    }
    let Some(task) = child.metadata.get("task_id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let id = roomkit::model::EventId::new(format!("task-placement-{task}"))?;
    let placed = kit
        .store()
        .get_event(&id)
        .await?
        .filter(|e| e.room_id == *parent && e.source.channel_id.as_str() == crate::names::TERMINAL)
        .and_then(|e| {
            e.metadata
                .get("task_placement")?
                .get("executor_target")
                .cloned()
        });
    Ok(placed)
}
