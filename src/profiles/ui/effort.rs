//! Reasoning controls for the selected agent in one conversation.
use super::*;
use crate::local_models::EffortLevels;

impl Profiles {
    pub(super) async fn effort(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: &SessionConfig,
        argument: &str,
    ) -> Result<CommandResult, String> {
        let mut state = self.state.lock().await;
        // A direct effort change leaves an already-saved connection's model
        // picker in flight. Opening an effort menu or budget form supersedes it.
        let direct = !matches!(argument, "" | "detect" | "budget");
        state
            .pending
            .take_if(|p| !matches!(p, PendingUi::ProviderModels(_) if direct));
        self.reread(kit, &mut state).await?;
        let profile = active(&state, current)?;
        if !state.store.uses_llama_cpp(&profile) {
            return self
                .provider_effort(kit, &mut state, current, &profile, argument)
                .await;
        }
        let target = (
            profile.id.as_str(),
            profile.provider.as_str(),
            profile.model.as_str(),
        );
        if ["default", "off"].contains(&argument) {
            return self.set_effort(kit, &mut state, current, argument).await;
        }
        if argument == "budget" {
            return Ok(budget_form(&mut state, current, &profile));
        }
        if argument.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            let _lease = state.store.edit_lease()?;
            return self
                .save_effort_budget(kit, &mut state, current.clone(), target, argument)
                .await;
        }
        let provider = state
            .store
            .provider(&profile.provider)
            .ok_or("Unknown provider")?;
        let local = self
            .local_models
            .provider(
                &profile,
                provider,
                &self.workspace,
                self.diagnostics.clone(),
            )
            .await?;
        let listing = match &state.pending {
            Some(PendingUi::ProviderModels(form)) => Some(form.clone()),
            _ => None,
        };
        drop(state);
        let levels = local.effort_levels(argument == "detect").await?;
        let mut state = self.state.lock().await;
        state.reload_providers()?;
        state.reload_agents()?;
        let profile = check_target(&state, current, target)?;
        if state.pending.as_ref().is_some_and(
            |p| !matches!(p, PendingUi::ProviderModels(form) if Some(form) == listing.as_ref()),
        ) {
            return Err("Another form was opened. Reopen /effort.".into());
        }
        match argument {
            "" | "detect" => Ok(local_menu(&mut state, current, &profile, levels)),
            level => match levels {
                EffortLevels::Native(ref offered) if offered.iter().any(|s| s == level) =>
                    self.set_effort(kit, &mut state, current, level).await,
                EffortLevels::NotLoaded => Err("Open /effort and load the model to discover its native levels, or set a token budget.".into()),
                _ => Err("This model did not advertise that effort level. Open /effort for its available controls.".into()),
            }
        }
    }

    async fn provider_effort(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &SessionConfig,
        profile: &Agent,
        argument: &str,
    ) -> Result<CommandResult, String> {
        let provider = state
            .store
            .provider(&profile.provider)
            .ok_or("Unknown provider")?;
        if provider.kind == ProviderKind::Uzu {
            let caps = self.uzu.model_capabilities(&profile.model).await?;
            if argument.is_empty() {
                return Ok(choices(
                    current,
                    "effort",
                    &format!("Reasoning · {}", profile.model),
                    mirai_choices(&caps),
                ));
            }
            let level = caps.effort_value(argument).ok_or("This Mirai model does not offer that effort. Open /effort for its available settings.")?;
            return self.set_effort(kit, state, current, level).await;
        } else if argument.is_empty() {
            return Ok(choices(
                current,
                "effort",
                "Reasoning effort · supported levels depend on the model",
                effort_choices(model::EFFORTS),
            ));
        }
        self.set_effort(kit, state, current, argument).await
    }

    async fn set_effort(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &SessionConfig,
        level: &str,
    ) -> Result<CommandResult, String> {
        let _lease = state.store.edit_lease()?;
        let profile = active(state, current)?;
        let llama_cpp = state.store.uses_llama_cpp(&profile);
        if level != "default" && !(model::EFFORTS.contains(&level) || llama_cpp && level == "off") {
            return Err("Choose a supported reasoning effort or provider default".into());
        }
        let mut running = conversation_settings(state, current, &profile);
        running.effort = (level != "default").then(|| level.to_owned());
        if level == "default" && llama_cpp {
            running.thinking_budget = None;
        }
        self.keep_running(kit, state, current.clone(), running)
            .await
    }

    pub(super) async fn save_effort_budget(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: SessionConfig,
        target: (&str, &str, &str),
        text: &str,
    ) -> Result<CommandResult, String> {
        state.reload_agents()?;
        state.reload_providers()?;
        let profile = check_target(state, &current, target)?;
        let budget = match text.trim() {
            "" => None,
            n => Some(n.parse().map_err(
                |_| "Enter a nonnegative token count, or leave it empty to use the agent setting",
            )?),
        };
        crate::local_models::validate_thinking_budget(
            ProviderKind::LlamaCpp,
            budget,
            profile.max_output_tokens,
        )?;
        let mut running = conversation_settings(state, &current, &profile);
        running.thinking_budget = budget;
        self.keep_running(kit, state, current, running).await
    }
}

pub(super) fn mirai_choices(caps: &crate::providers::uzu::Capabilities) -> Vec<Choice> {
    caps.efforts()
        .into_iter()
        .map(|(value, label)| choice(value, label, ""))
        .collect()
}

fn conversation_settings(
    state: &State,
    view: &SessionConfig,
    profile: &Agent,
) -> crate::sessions::Running {
    state
        .runtime
        .running
        .get(&(view.room.to_string(), profile.id.clone()))
        .cloned()
        .unwrap_or_else(|| conversation::own(profile))
}

fn active(state: &State, view: &SessionConfig) -> Result<Agent, String> {
    state
        .running_agent(view.room.as_str(), view.agent.as_str())
        .ok_or_else(|| "Configure an agent with /agents first".into())
}

fn check_target(
    state: &State,
    view: &SessionConfig,
    target: (&str, &str, &str),
) -> Result<Agent, String> {
    let agent = active(state, view)?;
    if (
        agent.id.as_str(),
        agent.provider.as_str(),
        agent.model.as_str(),
    ) != target
        || !state.store.uses_llama_cpp(&agent)
    {
        return Err("The local agent or model changed. Reopen /effort.".into());
    }
    Ok(agent)
}

fn budget_label(budget: Option<u32>) -> String {
    budget.map_or_else(|| "server default".into(), |n| format!("{n} tokens"))
}

fn budget_form(state: &mut State, view: &SessionConfig, agent: &Agent) -> CommandResult {
    let saved = state.budget_override(view.room.as_str(), &agent.id);
    let inherited = state.store.agent(&agent.id).and_then(|a| a.thinking_budget);
    let output = agent
        .max_output_tokens
        .unwrap_or_else(|| roomkit_providers_llamacpp::LlamaCppConfig::default().max_tokens);
    let form = FormSpec::new(
        uuid::Uuid::new_v4().to_string(),
        "effort",
        format!("Reasoning budget · {}", budget_label(agent.thinking_budget)),
        vec![field(
            "budget",
            "Reasoning tokens for this conversation",
            saved.map_or_else(String::new, |n| n.to_string()),
            &format!(
                "Output budget: {output} tokens. Enter a smaller number, 0 to disable reasoning, or leave empty to use the agent setting ({}).",
                budget_label(inherited)
            ),
            false,
            FieldKind::Text,
        )],
    );
    open_form(
        state,
        view,
        form,
        Target::ReasoningBudget {
            agent: agent.id.clone(),
            provider: agent.provider.clone(),
            model: agent.model.clone(),
        },
    )
}

fn local_menu(
    state: &mut State,
    view: &SessionConfig,
    agent: &Agent,
    levels: EffortLevels,
) -> CommandResult {
    let budget = choice(
        "budget",
        format!("Reasoning budget · {}", budget_label(agent.thinking_budget)),
        "Set a reasoning token limit for this conversation",
    );
    let (title, items) = match levels {
        EffortLevels::BudgetOnly => return budget_form(state, view, agent),
        EffortLevels::NotLoaded => (
            "Reasoning · model not loaded".into(),
            vec![
                budget,
                choice(
                    "detect",
                    "Load model to discover native levels",
                    "Starts the selected llama.cpp model",
                ),
            ],
        ),
        EffortLevels::Unreported => (
            "Reasoning · server did not report native levels".into(),
            vec![budget],
        ),
        EffortLevels::Native(levels) => {
            let mut items = vec![choice(
                "default",
                "Reset reasoning settings",
                "Use the default effort and inherit the agent’s token budget",
            )];
            if !levels.iter().any(|level| level == "off") {
                items.push(choice(
                    "off",
                    "Off",
                    "Disable thinking on templates with a thinking switch",
                ));
            }
            items.extend(
                levels
                    .into_iter()
                    .map(|level| choice(level.clone(), level, "Native model effort")),
            );
            items.push(budget);
            (
                format!(
                    "Reasoning effort · {}",
                    agent.local_effort().unwrap_or("default")
                ),
                items,
            )
        }
    };
    choices(view, "effort", &title, items)
}
