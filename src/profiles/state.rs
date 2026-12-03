//! What the profiles' state does with the engine: the agents' slots, and
//! what a view shows of the selected one.
use super::*;

impl State {
    pub(super) fn view(&self, view: &mut SessionConfig) {
        // The agent as it runs in the view's conversation.
        let agent = self.running_agent(view.room.as_str(), view.agent.as_str());
        let served = self.tools.contains_key(view.agent.as_str());
        view.can_attach_images = false;
        view.actor_names = self
            .store
            .agents()
            .into_iter()
            .map(|(a, _)| (a.id.as_str().into(), a.label))
            .collect();
        // What the application tells its views in a conversation, such as a
        // compaction's line, comes from the terminal's channel.
        view.actor_names
            .insert(crate::names::TERMINAL.into(), env!("CARGO_PKG_NAME").into());
        if let Some(profile) = agent {
            let kind = self
                .store
                .provider(&profile.provider)
                .map(|p| p.kind)
                .unwrap_or_default();
            view.can_attach_images =
                served && profile.vision && kind != crate::providers::ProviderKind::LlamaCpp;
            // Match the engine's usage identity, including Responses over OAuth.
            let mut model = ModelInfo::new(kind.name(), &profile.model)
                .with_effort(profile.reasoning_effort.as_deref().unwrap_or("default"));
            if kind == crate::providers::ProviderKind::LlamaCpp {
                if let Some(n) = profile.thinking_budget {
                    let effort = profile.reasoning_effort.as_ref().map_or_else(
                        || format!("{n} tokens"),
                        |level| format!("{level} · {n} tokens"),
                    );
                    model = model.with_effort(effort);
                }
                model.context_limit_hint = Some("/model → Agent context capacity".into());
                if let Some(label) = crate::local_models::display_name(&profile.model) {
                    model = model.with_display_name(label);
                }
            }
            view.model = Some(model);
            view.context_capacity = profile.context_window.or_else(|| {
                (kind == crate::providers::ProviderKind::LlamaCpp)
                    .then_some(crate::local_models::DEFAULT_CONTEXT.into())
            });
            view.pricing = self.pricing(&profile);
        } else {
            view.model = None;
            view.context_capacity = None;
            view.pricing = None;
        }
        let key = (view.room.to_string(), view.agent.to_string());
        view.submission_error = if let Some(reason) = self.unfitted.get(&key) {
            Some(reason.clone())
        } else if self.is_remote(view.agent.as_str())
            || self.tools.contains_key(view.agent.as_str())
        {
            None
        } else {
            Some(self.setup_error.clone().unwrap_or_else(|| "Configure a connection with /providers, then create or select an agent with /agents".into()))
        };
    }

    pub(super) fn pricing(&self, agent: &Agent) -> Option<roomkit_ai::ModelPricing> {
        let connection = self.store.provider(&agent.provider)?;
        list_price(connection, &agent.model, self.configured_price.as_ref())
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

    pub(super) fn install(
        &mut self,
        kit: &RoomKit<SqliteStore>,
        id: &str,
        agent: PreparedAgent,
        inventory: Inventory,
    ) -> Result<(), String> {
        self.put(kit, id, agent, inventory)?;
        self.setup_error = None;
        Ok(())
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
        self.compositions.insert(id.into(), inventory.composition);
        self.tools.insert(id.into(), inventory.tools);
        Ok(())
    }
}

impl State {
    pub(super) fn reload_agents(&mut self) -> Result<(), String> {
        self.noting_changes(ProfileStore::reload_agents)?;
        self.refresh_roster();
        Ok(())
    }

    pub(super) fn reload_providers(&mut self) -> Result<(), String> {
        self.noting_changes(ProfileStore::reload_providers)
    }

    pub(super) fn save_agent(&mut self, agent: Agent, scope: Scope) -> Result<(), String> {
        if self.is_remote(&agent.id) {
            return Err("This agent ID is reserved by --remote-worker".into());
        }
        let saved = self.store.save_agent(agent, scope);
        // A move can commit its destination even if writing the source fails.
        self.refresh_roster();
        saved
    }

    pub(super) fn update_agent(&mut self, agent: Agent) -> Result<(), String> {
        let saved = self.store.update_agent(agent);
        self.refresh_roster();
        saved
    }

    pub(super) fn remove_agent(&mut self, id: &str, next: Option<&str>) -> Result<(), String> {
        let removed = self.store.remove_agent(id, next);
        self.refresh_roster();
        removed
    }

    /// What each assembled agent is assembled from, as the files read now:
    /// its profile and its connection's.
    fn assembled_from(&self) -> BTreeMap<String, serde_json::Value> {
        let read = |id: &String| {
            let agent = self.store.agent(id);
            let connections = &self.store.providers().profiles;
            let connection = agent.as_ref().and_then(|a| connections.get(&a.provider));
            (id.clone(), serde_json::json!([agent, connection]))
        };
        self.tools.keys().map(read).collect()
    }

    /// Rereads files with `reread`, and notes the assembled agents whose
    /// profile or connection the reread changed: what this instance writes
    /// it holds already, so another one wrote them.
    fn noting_changes(
        &mut self,
        reread: impl FnOnce(&mut ProfileStore) -> Result<(), String>,
    ) -> Result<(), String> {
        let before = self.assembled_from();
        let reread = reread(&mut self.store);
        let after = self.assembled_from();
        let changed = before
            .into_iter()
            .filter(|(id, from)| after.get(id) != Some(from));
        self.outdated.extend(changed.map(|(id, _)| id));
        reread
    }
}
