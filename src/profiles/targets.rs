//! The agents a delegated task can be handed to (RMK-1532): the roster every
//! turn reads, kept as the agent files change, and a target's agent assembled
//! from its current settings as a task is handed to it.

use super::*;

impl State {
    /// Sets the roster to the agents this project can use, as the agent files
    /// read last list them; none while no agent is served `delegate_task`.
    pub(super) fn refresh_roster(&self) {
        let mut agents: Vec<_> = match self.runtime.delegation {
            Some(_) => self
                .store
                .agents()
                .into_iter()
                .map(|(agent, _)| crate::delegation::RosterEntry {
                    specialty: agent.specialty(),
                    id: agent.id,
                    label: agent.label,
                })
                .collect(),
            None => Vec::new(),
        };
        if self.runtime.remote_worker && self.runtime.delegation.is_some() {
            agents.push(crate::delegation::RosterEntry {
                id: crate::names::REMOTE_AGENT.into(),
                label: crate::remote::LABEL.into(),
                specialty: String::new(),
            });
        }
        self.runtime.roster.set(agents);
    }
}

impl Profiles {
    /// Makes agent `id` ready for a task handed to it: its slot holds its
    /// agent, assembled now from its profile, its connection, its skills and
    /// its MCP servers as they stand. A turn of that agent already running
    /// keeps the agent it began with. The view's selection is unchanged.
    ///
    /// # Errors
    ///
    /// Why the agent cannot run: unknown, or its connection or credential
    /// refused.
    pub(crate) async fn prepare_target(
        &self,
        kit: &RoomKit<SqliteStore>,
        id: &str,
    ) -> Result<(), String> {
        let mut state = self.state.lock().await;
        if state.runtime.is_remote(id) {
            return Ok(());
        }
        let agent = state.store.agent(id).ok_or("Unknown agent")?;
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("The agent references an unknown connection")?;
        let (runtime, inventory) = self.assemble(&agent, provider).await?;
        state.runtime.put(kit, id, runtime, inventory)
    }
}
