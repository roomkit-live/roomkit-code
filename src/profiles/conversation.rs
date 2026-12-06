//! The model and the effort an agent runs with in a conversation, which the
//! conversation keeps (`sessions::settings`): the agent's own when it starts
//! working there, then what `/model` and `/effort` set there. The agent's
//! own, set in `/agents`, are what a new conversation starts with: changing
//! them leaves the conversations that exist as they are.
//!
//! An agent holds one configuration of its own, and one more for each
//! conversation this instance opened that keeps another model or effort for
//! it: its turns there run with that one (`slot`).

use roomkit_tui_engine::CommandResult;

use super::*;
use crate::providers::ProviderKind;
use crate::sessions::Running;

/// The model and the effort that are `agent`'s own.
pub(super) fn own(agent: &Agent) -> Running {
    Running {
        model: agent.model.clone(),
        effort: agent.reasoning_effort.clone(),
        context: None,
        thinking_budget: None,
    }
}

impl State {
    pub(super) fn budget_override(&self, room: &str, id: &str) -> Option<u32> {
        let budget = self
            .runtime
            .running
            .get(&(room.to_owned(), id.to_owned()))?
            .thinking_budget?;
        let agent = self.store.agent(id)?;
        let provider = self.store.provider(&agent.provider)?;
        crate::local_models::validate_thinking_budget(
            provider.kind,
            Some(budget),
            agent.max_output_tokens,
        )
        .ok()
        .map(|()| budget)
    }

    fn apply_running(&self, agent: &mut Agent, running: &Running) {
        // The local agent configures its own llama-server window for every GGUF.
        // A hosted model instead uses the capacity advertised by its server.
        if running.model != agent.model && !self.store.uses_llama_cpp(agent) {
            agent.context_window = running.context;
        }
        if self.store.uses_llama_cpp(agent)
            && let Some(budget) = running.thinking_budget
        {
            agent.thinking_budget = Some(budget);
        }
        agent.model.clone_from(&running.model);
        agent.reasoning_effort.clone_from(&running.effort);
    }

    /// Agent `id` as it runs in `room`: its profile, with the model and the
    /// effort the conversation keeps for it.
    pub(super) fn running_agent(&self, room: &str, id: &str) -> Option<Agent> {
        let mut agent = self.store.agent(id)?;
        if let Some(running) = self.runtime.running.get(&(room.to_owned(), id.to_owned())) {
            self.apply_running(&mut agent, running);
        }
        Some(agent)
    }
}

impl Profiles {
    /// Verify the local profile and its credential source without contacting the provider.
    pub(crate) async fn check_connection(
        &self,
        current: &SessionConfig,
    ) -> roomkit_tui::protocol::PanelSection {
        use roomkit_tui::protocol::{PanelSection, SidebarTone as Tone};
        if current.submission_error.is_some() {
            return PanelSection::new("Conversation cannot send messages", "Open the conversation error for details and check its agent and model in Settings.").with_tone(Tone::Error);
        }
        let state = self.state.lock().await;
        let profile = state.running_agent(current.room.as_str(), current.agent.as_str());
        let Some((profile, connection)) = profile
            .as_ref()
            .and_then(|a| state.store.provider(&a.provider).map(|p| (a, p)))
        else {
            return PanelSection::new(
                "Provider connection unavailable",
                "Open Agents and choose a saved connection for this agent.",
            )
            .with_tone(Tone::Warning);
        };
        let local = match connection.kind {
            ProviderKind::Uzu => Some(crate::providers::uzu::check_platform()),
            ProviderKind::LlamaCpp => Some(crate::sync::blocking(|| {
                crate::local_models::check_installation(
                    &profile.model,
                    &self.workspace,
                    connection.llama_binary.as_deref(),
                )
            })),
            _ => None,
        };
        if let Some(result) = local {
            let title = format!("Provider · {}", connection.label);
            return match result {
                Ok(()) => PanelSection::new(title, "Local configuration checks passed. Model loading is checked on the next request.").with_tone(Tone::Neutral),
                Err(reason) => PanelSection::new(title, reason).with_tone(Tone::Error),
            };
        }
        let (note, tone) = match &connection.authentication {
            super::model::Authentication::Environment { variable }
                if std::env::var_os(variable).is_none_or(|v| v.is_empty()) =>
            {
                (
                    "The configured credential variable is missing or empty. Set it in the environment used to launch RoomKit.",
                    Tone::Error,
                )
            }
            super::model::Authentication::Stored { key } if key.trim().is_empty() => (
                "The saved credential is empty. Edit this connection in Providers.",
                Tone::Error,
            ),
            super::model::Authentication::ChatGpt { .. }
            | super::model::Authentication::Google { .. } => (
                "An account is configured. Verify its sign-in in Providers if requests fail.",
                Tone::Neutral,
            ),
            _ => (
                "Connection profile and local credential configuration are available.",
                Tone::Success,
            ),
        };
        PanelSection::new(format!("Provider · {}", connection.label), note).with_tone(tone)
    }

    /// Makes `view` show its agent as it runs in its conversation, with the
    /// model and the effort the conversation keeps for it.
    pub async fn settle(&self, kit: &RoomKit<SqliteStore>, view: &mut SessionConfig) {
        let mut state = self.state.lock().await;
        self.settle_in(kit, &mut state, view).await;
    }

    pub(super) async fn settle_in(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        view: &mut SessionConfig,
    ) {
        self.recall(kit, state, view).await;
        self.fit(state, view.room.as_str(), view.agent.as_str())
            .await;
        state.view(view, &self.uzu);
    }

    /// Reads what `view`'s conversation keeps for its agent, the first time
    /// this instance shows the agent there. A conversation that keeps
    /// nothing for it yet does from then on. A task's room keeps nothing:
    /// its agent runs there with its own. A record that cannot be read is
    /// read again the next time the agent is shown there, and nothing is
    /// kept over it meanwhile.
    async fn recall(&self, kit: &RoomKit<SqliteStore>, state: &mut State, view: &SessionConfig) {
        let (room, id) = (view.room.as_str(), view.agent.as_str());
        let key = (room.to_owned(), id.to_owned());
        if self.resources.tasks.root_of(room) != room || state.runtime.running.contains_key(&key) {
            return;
        }
        let Some(profile) = state.store.agent(id) else {
            return;
        };
        let Ok(kept) = crate::sessions::kept(kit, &view.room).await else {
            let fields = serde_json::json!({"session": room, "agent": id});
            self.diagnostics
                .record("conversation_settings_unread", fields, None);
            return;
        };
        let running = match kept.agents.get(id) {
            Some(running) => running.clone(),
            None => {
                let running = self.first(kit, state, view, &profile).await;
                let first = running.clone();
                // Kept in memory if not in the store: this launch honors it.
                let _ = crate::sessions::keep(kit, &view.room, |settings| {
                    settings.agents.insert(id.to_owned(), first);
                })
                .await;
                running
            }
        };
        state.runtime.running.insert(key, running);
    }

    /// What `profile`'s agent runs with in `view`'s conversation, which
    /// keeps nothing for it: its own model and effort. In a conversation it
    /// already answered in, stored before conversations kept their
    /// settings, the model is that of its last answer there, when it came
    /// from the kind of provider the agent still uses.
    async fn first(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &State,
        view: &SessionConfig,
        profile: &Agent,
    ) -> Running {
        let mut running = own(profile);
        let connection = state.store.provider(&profile.provider);
        let kind = connection.map(|connection| connection.kind.info().engine_name);
        let answered = crate::sessions::last_model(kit, &view.room, &view.agent).await;
        if let Some((provider, model)) = answered
            && Some(provider.as_str()) == kind
        {
            running.model = model;
        }
        running
    }

    /// Gives agent `id` the configuration it runs with in `room`: its own
    /// when the conversation keeps the agent's own model and effort, else
    /// one assembled for the conversation. One that cannot be assembled
    /// leaves the agent's turns there refused, with the reason, rather than
    /// run on another model.
    pub(super) async fn fit(&self, state: &mut State, room: &str, id: &str) {
        let key = (room.to_owned(), id.to_owned());
        let prepared = self
            .prepare_fit(state, room, id, state.runtime.running.get(&key))
            .await;
        state.runtime.install_fit(room, id, prepared);
    }

    async fn prepare_fit(
        &self,
        state: &State,
        room: &str,
        id: &str,
        running: Option<&Running>,
    ) -> Result<Option<PreparedAgent>, String> {
        let Some((mut profile, running)) = state.store.agent(id).zip(running) else {
            return Ok(None);
        };
        if !state.runtime.slots.contains_key(id)
            || (own(&profile) == *running && !self.mcp_service.has_session_tools(room))
        {
            return Ok(None);
        }
        state.apply_running(&mut profile, running);
        let connection = state.store.provider(&profile.provider);
        let assembled = match connection {
            Some(provider) => self.assemble_for(&profile, provider, Some(room)).await,
            None => Err("Configure the agent's provider with /agents".into()),
        };
        assembled.map(|(agent, _)| Some(agent)).map_err(|error| {
            let name = connection
                .filter(|provider| provider.kind == crate::providers::ProviderKind::LlamaCpp)
                .and_then(|_| crate::local_models::display_name(&running.model));
            format!(
                "{} is unavailable. {error}",
                name.as_deref().unwrap_or(&running.model)
            )
        })
    }

    /// Installs `runtime` as agent `id`'s own configuration, then gives the
    /// conversations this instance opened the one each keeps for it,
    /// assembled anew: what the agent's profile holds beside its model and
    /// effort, its instructions and tools, changed with it.
    pub(super) async fn installed(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        id: &str,
        runtime: PreparedAgent,
        inventory: Inventory,
    ) -> Result<(), String> {
        if state
            .runtime
            .install_when_idle(kit, &self.resources.tasks, id, runtime, inventory)?
        {
            self.refit(state, id).await;
        }
        Ok(())
    }

    /// Gives the conversations this instance opened the configuration each
    /// keeps for agent `id`, assembled anew.
    pub(super) async fn refit(&self, state: &mut State, id: &str) {
        let rooms: Vec<String> = state
            .runtime
            .running
            .keys()
            .filter(|(_, agent)| agent == id)
            .map(|(room, _)| room.clone())
            .collect();
        for room in rooms {
            self.fit(state, &room, id).await;
        }
    }

    /// Assembles anew every agent this instance assembled, other than
    /// `current`, that `affected` holds for: what they were assembled from,
    /// a connection, the skills or an MCP server, just changed. An agent
    /// left as it was would keep a replaced key or endpoint until the next
    /// launch. One that can no longer be assembled is disabled, with the
    /// reason recorded: its turns are refused until it is shown again,
    /// rather than run on what was replaced.
    pub(super) async fn reinstall_others(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &str,
        affected: impl Fn(&Agent) -> bool,
    ) {
        let assembled: Vec<String> = state.runtime.inventory.keys().cloned().collect();
        for id in assembled {
            if id == current || state.runtime.is_remote(&id) {
                continue;
            }
            let Some(agent) = state.store.agent(&id).filter(|agent| affected(agent)) else {
                continue;
            };
            if self.resources.tasks.agent_running(&id) {
                state.runtime.outdated.insert(id);
                continue;
            }
            if self.reassembled(kit, state, &agent).await.is_err() {
                state.runtime.disable_configuration(&id);
                state.runtime.outdated.insert(id.clone());
                let fields = serde_json::json!({"agent": id});
                self.diagnostics
                    .record("agent_reinstall_failed", fields, None);
            }
        }
    }

    /// Assembles `agent` again on what the files say, and fits it to the
    /// conversations it runs in.
    async fn reassembled(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        agent: &Agent,
    ) -> Result<(), String> {
        let connections = &state.store.providers().profiles;
        let connection = connections.get(&agent.provider);
        let connection = connection.ok_or("The agent references an unknown connection")?;
        let (runtime, inventory) = self.assemble(agent, connection).await?;
        state.runtime.put(kit, &agent.id, runtime, inventory)?;
        self.refit(state, &agent.id).await;
        Ok(())
    }

    /// Rereads the connections and the agents, then assembles again the
    /// agents the reread, or an earlier one, found changed by another
    /// instance: a menu showing their new connection or tools would else
    /// stand beside agents still running on the old ones.
    pub(super) async fn reread(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
    ) -> Result<(), String> {
        state.reload_providers()?;
        state.reload_agents()?;
        for id in std::mem::take(&mut state.runtime.outdated) {
            self.catch_up(kit, state, id).await;
        }
        Ok(())
    }

    /// Assembles the agent `id` again on what another instance wrote. Opening
    /// a menu takes no agent away: one that runs a task, whose turn a new
    /// assembly would let go of, or that cannot be assembled on what the
    /// files now say, stays as it was assembled and is tried at the next
    /// reread, the reason recorded.
    async fn catch_up(&self, kit: &RoomKit<SqliteStore>, state: &mut State, id: String) {
        let Some(agent) = state
            .store
            .agent(&id)
            .filter(|_| !state.runtime.is_remote(&id))
        else {
            return;
        };
        let busy = self.resources.tasks.agent_running(&id);
        if busy || self.reassembled(kit, state, &agent).await.is_err() {
            let fields = serde_json::json!({"agent": id, "running_a_task": busy});
            self.diagnostics.record("agent_left_outdated", fields, None);
            state.runtime.outdated.insert(id);
        }
    }

    /// Makes `running` what `view`'s agent runs with in its conversation,
    /// which keeps it. A task's room keeps nothing.
    pub(super) async fn adopt(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        view: &SessionConfig,
        running: Running,
    ) -> Result<(), String> {
        let (room, id) = (view.room.as_str(), view.agent.as_str());
        if self.resources.tasks.root_of(room) != room {
            return Ok(());
        }
        let mut running = running;
        running.thinking_budget = state.budget_override(room, id);
        let kept = running.clone();
        crate::sessions::keep(kit, &view.room, |settings| {
            settings.agents.insert(id.to_owned(), kept);
        })
        .await
        .map_err(|_| "Could not keep this conversation's model and effort")?;
        state
            .runtime
            .running
            .insert((room.to_owned(), id.to_owned()), running);
        self.fit(state, room, id).await;
        Ok(())
    }

    /// `/model` and `/effort` with a value: changes what the current agent
    /// runs with in this conversation, which keeps it. Nothing else changes:
    /// not the agent's own model and effort, set in `/agents`, nor what it
    /// runs with in another conversation.
    pub(super) async fn change_current(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: SessionConfig,
        change: impl FnOnce(&State, &mut Agent),
    ) -> Result<CommandResult, String> {
        let (room, id) = (current.room.as_str(), current.agent.as_str());
        let mut agent = state
            .running_agent(room, id)
            .ok_or("Configure an agent with /agents first")?;
        change(state, &mut agent);
        agent.validate()?;
        let mut running = own(&agent);
        // Another model than the agent's own runs with its own capacity.
        if !state.store.uses_llama_cpp(&agent)
            && state
                .store
                .agent(id)
                .is_some_and(|own| own.model != agent.model)
        {
            running.context = agent.context_window;
        }
        running.thinking_budget = state.budget_override(room, id);
        self.keep_running(kit, state, current, running).await
    }

    pub(super) async fn keep_running(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: SessionConfig,
        running: Running,
    ) -> Result<CommandResult, String> {
        let (room, id) = (current.room.as_str(), current.agent.as_str());
        if self.resources.tasks.root_of(room) != room {
            return Err(
                "A task runs with its agent's own model and effort; change them in its conversation"
                    .into(),
            );
        }
        let prepared = self.prepare_fit(state, room, id, Some(&running)).await?;
        crate::sessions::keep(kit, &current.room, |settings| {
            settings.agents.insert(id.to_owned(), running.clone());
        })
        .await
        .map_err(|_| "Could not keep this conversation's model and effort")?;
        state
            .runtime
            .running
            .insert((room.to_owned(), id.to_owned()), running);
        state.runtime.install_fit(room, id, Ok(prepared));
        let mut next = current;
        state.view(&mut next, &self.uzu);
        Ok(CommandResult::Switch(Box::new(next)))
    }
}
