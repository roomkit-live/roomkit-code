//! Assembling an agent from its profile, its connection, its skills and
//! its MCP servers as they stand.
use super::*;

impl Profiles {
    /// Validate and assemble an edit before saving it in its current scope.
    /// Only a successful write can replace the live configuration.
    pub(super) async fn update_configuration(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        agent: &Agent,
    ) -> Result<(), String> {
        agent.validate()?;
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("Unknown provider")?;
        let (prepared, inventory) = self.assemble(agent, provider).await?;
        state.update_agent(agent.clone())?;
        self.installed(kit, state, &agent.id, prepared, inventory)
            .await
    }

    /// Assembles `profile` on `provider`, as the agent's own configuration.
    pub(super) async fn assemble(
        &self,
        profile: &Agent,
        provider: &Provider,
    ) -> Result<(PreparedAgent, Inventory), String> {
        self.assemble_for(profile, provider, None).await
    }

    /// Assembles `profile` on `provider`: the agent's own configuration, or
    /// the one it runs with in `conversation`, which keeps a model or an
    /// effort of its own for it.
    pub(super) async fn assemble_for(
        &self,
        profile: &Agent,
        provider: &Provider,
        conversation: Option<&str>,
    ) -> Result<(PreparedAgent, Inventory), String> {
        self.assemble_channel(profile, provider, conversation, &profile.id)
            .await
    }

    pub(super) async fn assemble_channel(
        &self,
        profile: &Agent,
        provider: &Provider,
        conversation: Option<&str>,
        channel: &str,
    ) -> Result<(PreparedAgent, Inventory), String> {
        let inventory = self.executors.inventory();
        self.assemble_with_inventory(profile, provider, conversation, channel, inventory)
            .await
    }

    pub(super) async fn assemble_with_inventory(
        &self,
        profile: &Agent,
        provider: &Provider,
        conversation: Option<&str>,
        channel: &str,
        inventory: Option<crate::remote::pool::Inventory>,
    ) -> Result<(PreparedAgent, Inventory), String> {
        self.assemble_from(
            profile,
            provider,
            conversation,
            channel,
            inventory,
            &self.skills.snapshot(),
        )
        .await
    }

    pub(super) async fn assemble_from(
        &self,
        profile: &Agent,
        provider: &Provider,
        conversation: Option<&str>,
        channel: &str,
        inventory: Option<crate::remote::pool::Inventory>,
        catalogue: &skills::Catalogue,
    ) -> Result<(PreparedAgent, Inventory), String> {
        profile.validate()?;
        crate::local_models::validate_thinking_budget(
            provider.kind,
            profile.thinking_budget,
            profile.max_output_tokens,
        )?;
        if profile.reasoning_effort.as_deref() == Some("off")
            && provider.kind != crate::providers::ProviderKind::LlamaCpp
        {
            return Err("The off reasoning effort requires a llama.cpp connection".into());
        }
        provider.validate()?;
        let provider_instance = self.generation_provider(profile, provider).await?;
        let mut window = None;
        if provider.kind == crate::providers::ProviderKind::Uzu {
            let caps = self.uzu.capabilities(&provider_instance).await?;
            window = caps.context_window;
            if let Some(effort) = &profile.reasoning_effort
                && caps.effort_value(effort).is_none()
            {
                return Err(format!(
                    "This Mirai model does not support '{effort}' effort. Choose a supported level in /agents or /effort."
                ));
            }
            let selected = !profile.tools.is_empty()
                || !profile.skills.is_empty()
                || profile.mcp.values().any(|tools| !tools.is_empty())
                || conversation.is_some_and(|room| self.mcp_service.has_session_tools(room));
            if !caps.use_tools(selected)? {
                return crate::agent::text_chat(
                    channel,
                    &self.resources,
                    profile,
                    provider_instance,
                    conversation,
                    ceiling(profile, provider.kind, window),
                    self.images.clone(),
                )
                .map_err(|e| e.to_string());
            }
        }
        let extensions = crate::agent::Extensions {
            project_memory: self.project_memory.clone(),
            history: crate::project_memory::History::for_agent(
                self.conversation_store.as_ref(),
                channel,
            ),
            executor_inventory: inventory,
            skills: catalogue.selected(&profile.skills)?,
            skill_roots: catalogue.roots().to_vec(),
            mcp: self.mcp_service.selected(profile, conversation).await?,
            compact_tools: self.compact_tools,
            intent_required: self.require_tool_intent,
            max_tool_rounds: self.max_tool_rounds,
            unattended: self.unattended,
            planning: self.planning,
            delegation: !self.unattended,
            policy: self.policy.clone(),
            images: self.images.clone(),
            ceiling: ceiling(profile, provider.kind, window),
            human_input: self.asking.clone(),
            conversation: conversation.map(str::to_owned),
        };
        let created = crate::agent::create(
            &self.workspace,
            channel,
            &self.resources,
            profile,
            provider_instance,
            extensions,
        )
        .await
        .map_err(
            |_| "Could not configure this agent; verify its provider, credential and workspace",
        )?;
        Ok(created)
    }
}
