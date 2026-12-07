//! The agent channels installed in the engine and their per-room configurations.

use super::*;

pub(super) struct AgentRuntime {
    pub(super) remote_worker: bool,
    pub(super) instructions: Arc<crate::instructions::Instructions>,
    pub(super) compactions: Arc<crate::compaction::Compactions>,
    /// The files the agents' tools change, which a slot settles as it closes.
    pub(super) files: Arc<crate::files::Files>,
    access: Arc<crate::file_access::FileAccess>,
    policy: crate::permissions::Policy,
    pub(super) slots: BTreeMap<String, AgentSlot>,
    /// The requests of every agent's `ask_user`, which each slot declares to
    /// the engine as it registers.
    asking: Option<roomkit::human_input::HumanInputHandler>,
    pub(super) inventory: BTreeMap<String, Inventory>,
    /// The agents a task can be handed to, kept as the agent files change.
    pub(super) roster: Arc<crate::delegation::Roster>,
    /// What every agent's turns are told of what came before them.
    turn_ends: Arc<crate::turn_ends::TurnEnds>,
    /// What serves every agent's `delegate_task`, once the engine is up.
    pub(super) delegation: Option<roomkit::tasks::DelegateHandler<SqliteStore>>,
    pub(super) setup_error: Option<String>,
    /// The model and the effort each agent runs with in the conversations
    /// this instance opened, as each conversation keeps them: by room and
    /// agent.
    pub(super) running: BTreeMap<(String, String), crate::sessions::Running>,
    /// Why an agent could not be given the model and the effort a
    /// conversation keeps for it, by room and agent: its turns there do not
    /// start.
    pub(super) unfitted: BTreeMap<(String, String), String>,
    /// The assembled agents whose profile or connection a reread of the
    /// files changed: another instance wrote them, and these agents still
    /// run on what they were assembled from.
    pub(super) outdated: std::collections::BTreeSet<String>,
}

impl AgentRuntime {
    pub(super) fn new(
        resources: &crate::agent::Resources,
        policy: crate::permissions::Policy,
        asking: Option<roomkit::human_input::HumanInputHandler>,
        remote_worker: bool,
    ) -> Self {
        Self {
            access: resources.file_access.clone(),
            remote_worker,
            instructions: resources.instructions.clone(),
            compactions: resources.compactions.clone(),
            files: resources.files.clone(),
            policy,
            slots: BTreeMap::new(),
            asking,
            inventory: BTreeMap::new(),
            roster: resources.roster.clone(),
            turn_ends: resources.turn_ends.clone(),
            delegation: None,
            setup_error: None,
            running: BTreeMap::new(),
            unfitted: BTreeMap::new(),
            outdated: Default::default(),
        }
    }

    /// Registers agent `id`'s slot, holding `agent`, with the engine, which
    /// serves it the delegation tools.
    pub(super) fn register(
        &mut self,
        kit: &RoomKit<SqliteStore>,
        id: &ChannelId,
        agent: Option<PreparedAgent>,
    ) -> Result<(), String> {
        let slot = AgentSlot::new(
            id.clone(),
            None,
            self.policy.clone(),
            self.instructions.clone(),
            self.files.clone(),
            self.compactions.clone(),
            self.roster.clone(),
        )
        .with_access(self.access.clone())
        .with_turn_ends(self.turn_ends.clone())
        .with_human_input(self.asking.clone());
        kit.register_channel(slot.clone())
            .map_err(|_| "Could not register the agent")?;
        // Kept as soon as the engine holds it, which never registers it twice.
        self.slots.insert(id.as_str().into(), slot);
        if let Some(handler) = &self.delegation {
            crate::delegation::serve(kit, handler, id)
                .map_err(|_| "Could not serve the agent its delegation tools")?;
        }
        if let Some(agent) = agent {
            self.slots[id.as_str()].replace(agent.install());
        }
        Ok(())
    }

    pub(super) fn ensure_slot(
        &mut self,
        kit: &RoomKit<SqliteStore>,
        id: &str,
    ) -> Result<(), String> {
        if !self.slots.contains_key(id) {
            let channel = ChannelId::new(id).map_err(|_| "Invalid agent ID")?;
            self.register(kit, &channel, None)?;
        }
        Ok(())
    }

    pub(super) fn install_when_idle(
        &mut self,
        kit: &RoomKit<SqliteStore>,
        tasks: &crate::delegation::Tasks,
        id: &str,
        agent: PreparedAgent,
        inventory: Inventory,
    ) -> Result<bool, String> {
        if tasks.agent_running(id) {
            self.outdated.insert(id.to_owned());
            return Ok(false);
        }
        self.put(kit, id, agent, inventory)?;
        self.setup_error = None;
        Ok(true)
    }

    /// Puts `agent` in agent `id`'s slot, registering the slot first if needed.
    pub(super) fn put(
        &mut self,
        kit: &RoomKit<SqliteStore>,
        id: &str,
        agent: PreparedAgent,
        inventory: Inventory,
    ) -> Result<(), String> {
        if let Some(slot) = self.slots.get(id) {
            slot.replace(agent.install());
        } else {
            let channel = ChannelId::new(id).map_err(|_| "Invalid agent ID")?;
            self.register(kit, &channel, Some(agent))?;
        }
        self.inventory.insert(id.into(), inventory);
        Ok(())
    }

    /// Leaves agent `id` without a configuration: its turns are refused
    /// until it is assembled again, as it is shown.
    pub(super) fn disable_configuration(&mut self, id: &str) {
        if let Some(slot) = self.slots.get(id) {
            slot.disable();
        }
        self.inventory.remove(id);
    }

    pub(super) fn disable(&mut self, id: &str) {
        self.disable_configuration(id);
        // What the conversations keep for it is read again when it is shown.
        self.running.retain(|(_, agent), _| agent != id);
        self.unfitted.retain(|(_, agent), _| agent != id);
    }

    pub(super) fn install_fit(
        &mut self,
        room: &str,
        id: &str,
        prepared: Result<Option<PreparedAgent>, String>,
    ) {
        let Some(slot) = self.slots.get(id) else {
            return;
        };
        self.compactions.forget_in(room, id);
        let key = (room.to_owned(), id.to_owned());
        self.unfitted.remove(&key);
        match prepared {
            Ok(None) => slot.unfit(room),
            Ok(Some(runtime)) => slot.fit(room, Ok(runtime.install())),
            Err(reason) => {
                slot.fit(room, Err(reason.clone()));
                self.unfitted.insert(key, reason);
            }
        }
    }

    pub(super) fn is_remote(&self, id: &str) -> bool {
        self.remote_worker && id == crate::remote::AGENT
    }
}
