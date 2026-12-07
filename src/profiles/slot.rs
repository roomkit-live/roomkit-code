//! Stable engine identity, with an immutable configuration pinned for each turn.
use roomkit::model::{
    ChannelBinding, ChannelCapabilities, ChannelCategory, ChannelId, ChannelMediaType,
    ChannelOutput, ChannelType, EventType, InboundMessage, RoomContext, RoomEvent,
    SteeringDirective, TextContent,
};
use roomkit::{Channel, ChannelDeclaration, ChannelError};
use std::sync::{Arc, RwLock};

use crate::agent::CodeAgent;

/// The configuration an agent runs with in a conversation that keeps a model
/// or an effort of its own for it, or why it could not be assembled.
type Fitted = Result<Arc<CodeAgent>, String>;

#[derive(Clone)]
pub(super) struct AgentSlot {
    access: Option<Arc<crate::file_access::FileAccess>>,
    remote: Option<Arc<super::worker::WorkerAgents>>,
    instructions: Arc<crate::instructions::Instructions>,
    files: Arc<crate::files::Files>,
    compactions: Arc<crate::compaction::Compactions>,
    policy: crate::permissions::Policy,
    /// The agents a turn can hand a task to.
    roster: Arc<crate::delegation::Roster>,
    /// What a turn is told of how the agent's previous turn ended, and of a
    /// restart since.
    turn_ends: Arc<crate::turn_ends::TurnEnds>,
    id: ChannelId,
    current: Arc<RwLock<Option<Arc<CodeAgent>>>>,
    retired: Arc<RwLock<Vec<std::sync::Weak<CodeAgent>>>>,
    /// The conversations that keep a model or an effort of their own for
    /// the agent, by room: the configuration it runs with there, or why it
    /// could not be assembled.
    fitted: Arc<RwLock<std::collections::HashMap<String, Fitted>>>,
    /// The requests its agents' `ask_user` opens, which the engine
    /// announces once the slot declares them as it registers.
    human_input: Option<roomkit::human_input::HumanInputHandler>,
}
impl AgentSlot {
    pub fn new(
        id: ChannelId,
        agent: Option<CodeAgent>,
        policy: crate::permissions::Policy,
        instructions: Arc<crate::instructions::Instructions>,
        files: Arc<crate::files::Files>,
        compactions: Arc<crate::compaction::Compactions>,
        roster: Arc<crate::delegation::Roster>,
    ) -> Self {
        Self {
            access: None,
            remote: None,
            instructions,
            files,
            compactions,
            policy,
            roster,
            turn_ends: Arc::default(),
            id,
            current: Arc::new(RwLock::new(agent.map(Arc::new))),
            retired: Arc::default(),
            fitted: Arc::default(),
            human_input: None,
        }
    }

    pub(super) fn with_access(mut self, access: Arc<crate::file_access::FileAccess>) -> Self {
        self.access = Some(access);
        self
    }

    /// The slot whose turns read in `turn_ends` what came before them, as
    /// the application's other agents do.
    pub fn with_turn_ends(mut self, turn_ends: Arc<crate::turn_ends::TurnEnds>) -> Self {
        self.turn_ends = turn_ends;
        self
    }

    /// Route tool permissions for this slot to the room owner.
    pub(super) fn on_remote_executor(mut self, agents: super::worker::WorkerAgents) -> Self {
        self.remote = Some(Arc::new(agents));
        self
    }

    /// The slot whose agents' questions open requests on `handler`.
    pub fn with_human_input(
        mut self,
        handler: Option<roomkit::human_input::HumanInputHandler>,
    ) -> Self {
        self.human_input = handler;
        self
    }
    /// Whether the agent answers `event`: one addressed to it, as the view
    /// addresses a person's message to the selected agent, or in the room of
    /// a task handed to it, where the engine writes the task to the room's
    /// agents without addressing it (RMK-1532).
    fn answers(&self, event: &RoomEvent, context: &RoomContext) -> bool {
        match &event.addressed_to {
            Some(ids) => ids.contains(&self.id),
            None => context
                .room
                .metadata
                .get("task_agent_id")
                .and_then(|agent| agent.as_str())
                .is_some_and(|agent| agent == self.id.as_str()),
        }
    }
    pub fn replace(&self, agent: CodeAgent) {
        self.retire(crate::sync::write(&self.current).replace(Arc::new(agent)));
    }
    pub fn disable(&self) {
        self.retire(crate::sync::write(&self.current).take());
        for (_, prior) in crate::sync::write(&self.fitted).drain() {
            self.retire(prior.ok());
        }
    }
    /// Makes the agent's turns in conversation `room` run with `agent`, the
    /// configuration the conversation keeps for it, or refuse to start for
    /// the reason given.
    pub fn fit(&self, room: &str, agent: Result<CodeAgent, String>) {
        let old = crate::sync::write(&self.fitted).insert(room.into(), agent.map(Arc::new));
        self.retire(old.and_then(Result::ok));
    }
    /// Makes the agent's turns in `room` run with its own configuration.
    pub fn unfit(&self, room: &str) {
        let old = crate::sync::write(&self.fitted).remove(room);
        self.retire(old.and_then(Result::ok));
    }
    /// The configuration a turn in `room` runs with: the conversation's
    /// when it keeps one, else the agent's own. A conversation whose own
    /// could not be assembled runs no turn, rather than one on another
    /// model.
    pub(super) fn configuration(&self, room: &str) -> Fitted {
        if let Some(fitted) = crate::sync::read(&self.fitted).get(room) {
            return fitted.clone();
        }
        let own = crate::sync::read(&self.current).clone();
        own.ok_or_else(|| "Configure a provider and agent first".to_owned())
    }
    /// Every configuration the slot holds.
    fn retire(&self, previous: Option<Arc<CodeAgent>>) {
        let mut retired = crate::sync::write(&self.retired);
        retired.retain(|agent| agent.strong_count() > 0);
        if let Some(agent) = previous {
            retired.push(Arc::downgrade(&agent));
        }
    }

    fn configurations(&self) -> Vec<Arc<CodeAgent>> {
        if let Some(remote) = &self.remote {
            return remote.runtimes();
        }
        let own = crate::sync::read(&self.current).clone();
        let fitted = crate::sync::read(&self.fitted);
        let fitted = fitted.values().filter_map(|agent| agent.clone().ok());
        let mut agents: Vec<_> = own.into_iter().chain(fitted).collect();
        agents.extend(
            crate::sync::read(&self.retired)
                .iter()
                .filter_map(std::sync::Weak::upgrade),
        );
        agents
    }
    /// What a turn reads as it starts: its mode's instruction, what a
    /// delegated task's worker must know, the agents it can hand a task to,
    /// how the agent's previous turn ended when not with an answer and
    /// whether the application restarted since, then what the application
    /// tells it (`told`), then the project's instructions unless the agent's
    /// history still holds them as they are. What the engine tells it comes
    /// first ([`engine_first`]).
    async fn instruction(
        &self,
        event: &RoomEvent,
        history: &[RoomEvent],
        told: Option<String>,
        worker: Option<&'static str>,
        profile: &str,
        tool_snapshot: Option<&str>,
    ) -> String {
        let (room, agent) = (event.room_id.as_str(), self.id.as_str());
        // Its answers and its rows of tool calls, whose results carry the
        // nested rules it read.
        let earlier = history
            .iter()
            .any(|past| past.id != event.id && past.source.channel_id == self.id);
        self.instructions.begin(room, agent, earlier).await;
        let mut project = self.instructions.load(vec![], true).await.render();
        if let Some(access) = &self.access {
            let note = crate::sync::blocking(|| access.note(room));
            if !note.is_empty() {
                project.push_str("\n\n");
                project.push_str(&note);
            }
        }
        if let Some(tools) = tool_snapshot {
            project.push_str("\n\n");
            project.push_str(tools);
        }
        self.compactions.tell_snapshot(room, agent, &project);
        let (engine, told) = engine_first(event, told);
        let mut parts: Vec<String> = engine.into_iter().collect();
        let permission = if self.remote.is_some() {
            format!(
                "You are running on the remote {}/{} executor as profile {profile} in its own workspace. The parent conversation controls permissions for each tool call. Describe file paths as relative to this worker.",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        } else {
            self.policy.instruction(room).to_owned()
        };
        parts.push(permission);
        parts.extend(worker.map(str::to_owned));
        // A task's agent hands nothing on (`delegation::nesting_refusal`).
        if worker.is_none() {
            parts.extend(self.roster.instruction(agent));
        }
        parts.extend(self.turn_ends.begin(&self.id, event, history));
        parts.extend(told);
        if !self.still_read(&project, event, history, profile) {
            parts.push(project);
        }
        parts.join("\n\n")
    }

    /// Whether the agent's turn on `event`, reading `history`, still holds
    /// `project` as the latest snapshot it read. Only a history that compacts
    /// by tiers is trusted to: a window of messages may overflow the model's,
    /// and the kit's emergency compaction keeps whole only the turn's input,
    /// where the snapshot then rides. A standalone instruction reads no
    /// history.
    fn still_read(
        &self,
        project: &str,
        event: &RoomEvent,
        history: &[RoomEvent],
        profile: &str,
    ) -> bool {
        let room = event.room_id.as_str();
        if roomkit_core::rules::instructions::is_standalone(event)
            || !self.compactions.bounded(room, profile)
        {
            return false;
        }
        let compacted = self.compactions.get(room, self.id.as_str());
        let view = crate::instructions::View {
            from: compacted.as_ref().map_or(0, |compacted| compacted.from),
            carried: compacted
                .as_ref()
                .and_then(|compacted| compacted.snapshot.as_deref()),
        };
        crate::instructions::still_read(project, history, &self.id, event, &view)
    }

    /// What the agent receives for `event`. Keep the delivered user event intact,
    /// including images and its durable identity: the delegated channel receives
    /// an application Instruction after it, in this same turn. It is never
    /// committed as a user's words or inserted into the system prompt/tool
    /// schemas: the kit keeps it as the agent's own row, which its later turns
    /// replay where it was read (roomkit-rs RMK-1407). The engine's transcript
    /// renderer distinguishes application instructions from participant text.
    async fn turn_input(
        &self,
        event: RoomEvent,
        context: &mut RoomContext,
        profile: &str,
        tool_snapshot: Option<&str>,
    ) -> RoomEvent {
        match event.r#type {
            EventType::Message => {
                if !context.recent_events.iter().any(|past| past.id == event.id) {
                    context.recent_events.push(event.clone());
                }
                let worker = crate::delegation::worker_note(&context.room);
                let instruction = self
                    .instruction(
                        &event,
                        &context.recent_events,
                        None,
                        worker,
                        profile,
                        tool_snapshot,
                    )
                    .await;
                let mut input = RoomEvent::new(
                    event.room_id.clone(),
                    event.source.clone(),
                    TextContent::new(instruction),
                );
                input.r#type = EventType::Instruction;
                input.addressed_to = event.addressed_to.clone();
                input.index = event.index;
                input
            }
            // A turn started without a message, as to answer one handed to a
            // turn that was cut: an instruction, which it reads with its mode
            // and the project's instructions, as any turn does.
            EventType::Instruction => {
                let told = roomkit_core::rules::transcoding::text_of(&event.content);
                let worker = crate::delegation::worker_note(&context.room);
                let instruction = self
                    .instruction(
                        &event,
                        &context.recent_events,
                        Some(told),
                        worker,
                        profile,
                        tool_snapshot,
                    )
                    .await;
                let mut input = event;
                input.content = TextContent::new(instruction).into();
                input
            }
            _ => event,
        }
    }
}
/// `told`, as what opens the turn's text when the engine wrote `event`
/// (only it sets the runtime record), else as what follows the application's
/// own parts. The engine keeps the header of a task's result it hands back
/// only where the text opens, and replaces a copy of it anywhere else
/// (roomkit-rs 03a1082, RMK-645).
fn engine_first(event: &RoomEvent, told: Option<String>) -> (Option<String>, Option<String>) {
    let written_by_engine = event
        .metadata
        .get(roomkit_core::rules::transcript::RUNTIME_RECORD)
        .is_some_and(serde_json::Value::is_string);
    if written_by_engine {
        (told, None)
    } else {
        (None, told)
    }
}
impl Channel for AgentSlot {
    fn channel_id(&self) -> ChannelId {
        self.id.clone()
    }
    fn human_input_handler(&self) -> Option<roomkit::human_input::HumanInputHandler> {
        self.human_input.clone()
    }
    fn channel_type(&self) -> ChannelType {
        ChannelType::AI
    }
    fn category(&self) -> ChannelCategory {
        ChannelCategory::Intelligence
    }
    /// Stable transport accepts media; each turn selects an opt-in vision provider.
    fn capabilities(&self) -> ChannelCapabilities {
        let mut capabilities = ChannelCapabilities::default();
        capabilities.media_types.insert(ChannelMediaType::Media);
        capabilities.supports_media = true;
        capabilities
    }
    /// The history each agent's turn reads, a memory that compacts reading
    /// all of it since its last compaction: the kit sizes the context it
    /// hands the slot by it, as it reads the slot's declaration once, when
    /// the slot is registered, whatever agent it holds then.
    fn recent_events_window(&self) -> usize {
        crate::compaction::WINDOW
    }
    /// A message written while an agent's turn runs goes to that turn, which
    /// reads it at its next step. The kit reads this on the registered
    /// channel, the slot, whatever agent it holds.
    fn steers_room_turns(&self) -> bool {
        true
    }
    /// Steered turns run one after the other, as an AI channel that steers
    /// declares.
    fn serializes_room_turns(&self) -> bool {
        true
    }
    /// The kit hands a steered message to the turn through the registered
    /// channel: the agent holding the turn's loop reads it. Every
    /// configuration is asked: one that holds no loop of the turn still
    /// answers, with none reached. An agent replaced since the turn began
    /// has no loop for it; the message then gets a turn of its own.
    fn steer_turn(&self, directive: &SteeringDirective, turn_id: &str) -> Option<usize> {
        self.configurations()
            .iter()
            .filter_map(|agent| agent.steer_turn(directive, turn_id))
            .reduce(|reached, more| reached + more)
    }
    /// The slot's own answers, and the tools a room serves its turns, as an AI
    /// channel takes them: `delegate_task`, `task_status` and `cancel_task`
    /// (RMK-1532). The kit reads this on the registered slot, once.
    fn declaration(&self) -> ChannelDeclaration {
        let mut declared = ChannelDeclaration::new(self.channel_id());
        declared.channel_type = self.channel_type();
        declared.category = self.category();
        declared.capabilities = self.capabilities();
        declared.takes_owner_tools = true;
        declared.recent_events_window = self.recent_events_window();
        declared.serializes_room_turns = self.serializes_room_turns();
        declared.steers_room_turns = self.steers_room_turns();
        declared
    }
    async fn handle_inbound(
        &self,
        _: InboundMessage,
        _: RoomContext,
    ) -> Result<RoomEvent, ChannelError> {
        Err("AI channel does not accept inbound messages".into())
    }
    /// An intelligence channel is not delivered to: its turn is its
    /// `on_event()`.
    async fn deliver(
        &self,
        _: RoomEvent,
        _: ChannelBinding,
        _: RoomContext,
    ) -> Result<ChannelOutput, ChannelError> {
        Ok(ChannelOutput::empty())
    }
    async fn on_event(
        &self,
        event: RoomEvent,
        binding: ChannelBinding,
        mut context: RoomContext,
    ) -> Result<ChannelOutput, ChannelError> {
        if !self.answers(&event, &context) {
            return Ok(ChannelOutput::default());
        }
        let (profile, agent) = match &self.remote {
            Some(remote) => remote.select(&context)?,
            None => (
                self.id.as_str(),
                self.configuration(context.room.id.as_str())?,
            ),
        };
        // A delegated task's room takes its conversation's mode.
        self.policy.adopt(&context.room);
        // A text-only chat answers the message directly. The coding preamble names
        // workspace tools and delegation actions that this agent cannot perform.
        let input = if agent.provider().is_some_and(|p| p.is_text_chat()) {
            event
        } else {
            let tool_snapshot = agent.provider().and_then(|p| p.tool_snapshot());
            self.turn_input(event, &mut context, profile, tool_snapshot)
                .await
        };
        // The current instruction can carry the next store index. Only stored
        // history and the actual input message belong to this turn's snapshot.
        let current = if input.r#type == EventType::Message {
            input.index
        } else {
            0
        };
        let read_through = context
            .recent_events
            .iter()
            .fold(current, |last, row| last.max(row.index));
        if !self.compactions.bounded(context.room.id.as_str(), profile) {
            crate::voice::history::after_coding_replies(
                &mut context.recent_events,
                self.id.as_str(),
            );
        }
        let output = agent.on_event(input, binding, context).await?;
        output
            .response_metadata
            .insert(crate::voice::history::READ_THROUGH, read_through.into());
        Ok(output)
    }
    /// Records what the shell calls the kit's close cut changed, while the
    /// kit's store is still open: it closes the store after its channels.
    /// The agents share one file tracker, which waits for them once. Then
    /// closes the agents, which leave their providers open since roomkit-rs
    /// 93b5fa1 (RMK-1635): those hold nothing to release. The host closes
    /// what serves their tools.
    async fn close(&self) {
        self.files.settle(crate::timeouts::SETTLE).await;
        for agent in self.configurations() {
            agent.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "A broken fixture fails the test")]
    use super::*;

    /// The kit sizes the history it hands a turn by the largest window the
    /// room's channels declare, read once as the slot is registered: the
    /// slot declares its agents' history, whatever agent it holds then. It
    /// also reads there that the agents steer their turns.
    #[test]
    fn the_slot_declares_its_agents_history_media_and_steering() {
        let root = tempfile::tempdir().unwrap();
        let slot = AgentSlot::new(
            ChannelId::new("code").unwrap(),
            None,
            crate::permissions::Policy::new(crate::permissions::Mode::Ask),
            crate::instructions::Instructions::new(root.path(), root.path()),
            crate::files::Files::new(root.path()),
            std::sync::Arc::new(crate::compaction::Compactions::new(root.path())),
            std::sync::Arc::default(),
        );
        let declared = slot.declaration();
        assert!(declared.steers_room_turns && declared.serializes_room_turns);
        // The tools a room serves reach its turns: delegation (RMK-1532).
        assert!(declared.takes_owner_tools);
        assert_eq!(declared.recent_events_window, crate::compaction::WINDOW);
        assert_eq!(declared.category, ChannelCategory::Intelligence);
        assert!(declared.capabilities.supports_media);
        assert!(
            declared
                .capabilities
                .media_types
                .contains(&ChannelMediaType::Media)
        );
    }
}
