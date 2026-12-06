//! What the profiles' state does with the engine: the agents' slots, and
//! what a view shows of the selected one.
use super::*;

impl State {
    pub(super) fn view(&self, view: &mut SessionConfig, uzu: &crate::providers::uzu::Models) {
        // The agent as it runs in the view's conversation.
        let agent = self.running_agent(view.room.as_str(), view.agent.as_str());
        let served = self.runtime.inventory.contains_key(view.agent.as_str());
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
            view.can_attach_images = served
                && if kind == crate::providers::ProviderKind::Uzu {
                    self.runtime
                        .slots
                        .get(view.agent.as_str())
                        .and_then(|slot| slot.configuration(view.room.as_str()).ok())
                        .is_some_and(|agent| {
                            agent
                                .provider()
                                .is_some_and(roomkit_ai::AiProvider::supports_vision)
                        })
                } else {
                    profile.vision
                };
            // Match the engine's usage identity, including Responses over OAuth.
            let effort = if kind == crate::providers::ProviderKind::LlamaCpp {
                profile.local_effort()
            } else {
                profile.reasoning_effort.as_deref()
            };
            let mut model = ModelInfo::new(kind.info().engine_name, &profile.model)
                .with_effort(effort.unwrap_or("default"));
            if kind == crate::providers::ProviderKind::LlamaCpp {
                if let Some(n) = profile.thinking_budget {
                    let effort = effort.map_or_else(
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
            view.context_capacity = profile.context_window.or_else(|| match kind {
                crate::providers::ProviderKind::LlamaCpp => {
                    Some(crate::local_models::DEFAULT_CONTEXT.into())
                }
                crate::providers::ProviderKind::Uzu => uzu
                    .known(&profile.model)
                    .and_then(|caps| caps.context_window),
                _ => None,
            });
            view.pricing = self.pricing(&profile);
        } else {
            view.model = None;
            view.context_capacity = None;
            view.pricing = None;
        }
        let key = (view.room.to_string(), view.agent.to_string());
        view.commands.retain(|cmd| cmd.name != "setup");
        view.submission_error = if let Some(reason) = self.runtime.unfitted.get(&key) {
            Some(reason.clone())
        } else if self.runtime.is_remote(view.agent.as_str())
            || self.runtime.inventory.contains_key(view.agent.as_str())
        {
            None
        } else if view.agent.as_str() == "code" && self.store.selected().is_none() {
            // An unfinished first session already names the placeholder channel on disk.
            let mut setup = roomkit_tui::protocol::CommandSpec::new(
                "setup",
                if self.store.providers().profiles.is_empty() {
                    "An agent uses a model to answer questions about your project. Connect an account, an API key, or a local model to get started."
                } else {
                    "Your connection is saved. Choose a model for your agent, then send your first message."
                },
            );
            setup.setup_label = Some("Set up your first agent".into());
            view.commands.push(setup);
            Some(
                "Open /setup to connect a provider and choose a model for your first agent.".into(),
            )
        } else {
            Some(
                self.runtime
                    .setup_error
                    .clone()
                    .unwrap_or_else(|| "Select an agent with /agents.".into()),
            )
        };
    }

    pub(super) fn pricing(&self, agent: &Agent) -> Option<roomkit_ai::ModelPricing> {
        let connection = self.store.provider(&agent.provider)?;
        list_price(connection, &agent.model, self.configured_price.as_ref())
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
        if self.runtime.is_remote(&agent.id) {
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
        self.runtime.inventory.keys().map(read).collect()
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
        self.runtime.outdated.extend(changed.map(|(id, _)| id));
        reread
    }
}
