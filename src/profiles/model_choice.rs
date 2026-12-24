//! Choosing a model among those a connection serves: right after a
//! connection is added, for a new agent and for an existing one in
//! `/agents`, and for the current agent with `/model`.
use roomkit_tui::protocol::{Choice, Event};
use roomkit_tui_engine::CommandResult;

use super::discovery::discover;
use super::ui::local::Destination;
use super::ui::{Action, choice, choices, provider_choices};
use super::*;
use crate::providers::ProviderKind;

/// One model a connection serves: its ID, the name it is shown by, and its
/// reported capacity when its server tells it.
struct Served {
    id: String,
    name: String,
    capacity: Option<u64>,
}

impl Profiles {
    pub(super) async fn model_options(&self, provider: &Provider) -> Result<Vec<Choice>, String> {
        match provider.kind {
            ProviderKind::LlamaCpp => crate::sync::blocking(|| {
                let cache = crate::local_models::cache::Cache::locate()?;
                Ok(cache
                    .models()
                    .into_iter()
                    .map(|f| Choice::new(f.id(), f.name))
                    .collect())
            }),
            ProviderKind::Uzu => {
                let entries = crate::local_models::mirai::models().await?;
                Ok(entries
                    .into_iter()
                    .filter(|e| e.installed)
                    .map(|e| {
                        self.remember_mirai(&provider.id, &e);
                        Choice::new(&e.checkpoint.repo, &e.checkpoint.repo)
                    })
                    .collect())
            }
            _ => Ok(self
                .served(provider)
                .await?
                .into_iter()
                .map(|m| Choice::new(m.id, m.name))
                .collect()),
        }
    }

    pub(super) fn remember_mirai(&self, provider: &str, entry: &crate::local_models::mirai::Entry) {
        self.uzu
            .remember(&entry.checkpoint.repo, &entry.capabilities);
        let key = (provider.to_owned(), entry.checkpoint.repo.clone());
        let mut reported = crate::sync::lock(&self.reported);
        if let Some(window) = entry.capabilities.context_window {
            reported.insert(key, window);
        } else {
            reported.remove(&key);
        }
    }

    /// The models `provider` serves: a ChatGPT account's, as the account
    /// lists them; any other connection's, as its server's `GET /models`
    /// does.
    async fn served(&self, provider: &Provider) -> Result<Vec<Served>, String> {
        if let Authentication::ChatGpt { account } = &provider.authentication {
            let models = self
                .accounts
                .chatgpt()?
                .models(account)
                .await
                .map_err(|e| e.to_string())?;
            if models.is_empty() {
                return Err("This ChatGPT account returned no available models".into());
            }
            return Ok(models
                .into_iter()
                .map(|m| Served {
                    id: m.id,
                    name: m.name,
                    capacity: None,
                })
                .collect());
        }
        let served: Vec<Served> = discover(provider, &self.accounts)
            .await?
            .into_iter()
            .map(|(id, capacity)| Served {
                name: id.clone(),
                id,
                capacity,
            })
            .collect();
        let mut reported = crate::sync::lock(&self.reported);
        reported.retain(|(connection, _), _| *connection != provider.id);
        for model in &served {
            if let Some(capacity) = model.capacity {
                reported.insert((provider.id.clone(), model.id.clone()), capacity);
            }
        }
        Ok(served)
    }

    /// The context capacity `connection`'s server reported for `model` in
    /// its latest listing.
    pub(super) fn reported(&self, connection: &str, model: &str) -> Option<u64> {
        let key = (connection.to_owned(), model.to_owned());
        crate::sync::lock(&self.reported).get(&key).copied()
    }

    /// `agent` on `model`, with the capacity its server reported for it, or
    /// none, the kit's catalogue then deciding: a capacity is its model's,
    /// and the compaction takes it as its ceiling. The
    /// same model keeps its capacity.
    pub(super) fn switch(&self, state: &State, agent: &mut Agent, model: &str) {
        if agent.model != model {
            agent.model = model.into();
            self.model_defaults(state, agent, true, true);
        }
    }

    /// Apply defaults for a newly selected model, preserving explicit form edits.
    pub(super) fn model_defaults(
        &self,
        state: &State,
        agent: &mut Agent,
        inherit_context: bool,
        inherit_effort: bool,
    ) {
        if state.store.uses_llama_cpp(agent) {
            return;
        }
        if inherit_context {
            agent.context_window = self.reported(&agent.provider, &agent.model);
        }
        if inherit_effort
            && agent.reasoning_effort.as_deref().is_some_and(|level| {
                if state
                    .store
                    .provider(&agent.provider)
                    .is_some_and(|p| p.kind == ProviderKind::Uzu)
                {
                    self.uzu
                        .known(&agent.model)
                        .is_none_or(|caps| caps.effort_value(level).is_none())
                } else {
                    level == "off"
                }
            })
        {
            agent.reasoning_effort = None;
        }
    }

    /// The models `provider` serves, each opening the form of a new agent
    /// that uses it, under `title`, then the choice to type another ID.
    pub(super) async fn creation_choices(
        &self,
        current: &SessionConfig,
        provider: &Provider,
        title: &str,
    ) -> Result<CommandResult, String> {
        if provider.kind == ProviderKind::LlamaCpp {
            return Destination::New(provider.id.clone()).menu(current);
        }
        if provider.kind == ProviderKind::Uzu {
            return self
                .mirai_menu(current, &Destination::New(provider.id.clone()), true)
                .await;
        }
        let served = self.served(provider).await?;
        let entries = served
            .into_iter()
            .map(|m| {
                choice(
                    Action::NewAgentOn {
                        provider: &provider.id,
                        model: &m.id,
                        typed: false,
                    }
                    .to_string(),
                    m.name,
                    m.capacity.map_or_else(
                        || "Create agent with this model".into(),
                        |n| format!("Reported capacity: {n} tokens · create agent"),
                    ),
                )
            })
            .chain(std::iter::once(typed_model(&provider.id)))
            .collect();
        Ok(choices(current, "providers", title, entries))
    }

    /// `+ Add agent` in `/agents`: the connection to create it on, then that
    /// connection's models; the models at once when there is one connection,
    /// or when `connection` names it.
    pub(super) async fn new_agent(
        &self,
        state: tokio::sync::MutexGuard<'_, State>,
        current: SessionConfig,
        connection: &str,
    ) -> Result<CommandResult, String> {
        let connections = &state.store.providers().profiles;
        let only = if connections.len() == 1 {
            connections.keys().next().map(String::as_str)
        } else {
            None
        };
        let Some(id) = Some(connection).filter(|c| !c.is_empty()).or(only) else {
            if connections.is_empty() {
                return Ok(provider_choices(&state.store, &current));
            }
            let entries = connections
                .values()
                .map(|p| {
                    choice(
                        Action::NewAgent(&p.id).to_string(),
                        &p.label,
                        p.kind.info().label,
                    )
                })
                .collect();
            return Ok(choices(
                &current,
                "agents",
                "New agent · choose its connection",
                entries,
            ));
        };
        let provider = connections.get(id).ok_or("Unknown provider")?.clone();
        // A listing reads a server: the other profile commands do not wait on it.
        drop(state);
        let title = "New agent · choose its model";
        Ok(self
            .creation_choices(&current, &provider, title)
            .await
            .unwrap_or_else(|error| unlisted(&current, &provider.id, error)))
    }

    /// `Change model` of agent `id` in `/agents`: the models its connection
    /// serves, each opening the agent's form with that model.
    pub(super) async fn agent_models(
        &self,
        state: tokio::sync::MutexGuard<'_, State>,
        current: SessionConfig,
        id: &str,
    ) -> Result<CommandResult, String> {
        let agent = state.store.agent(id).ok_or("Unknown agent")?;
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("Unknown provider")?
            .clone();
        // A listing reads a server: the other profile commands do not wait on it.
        drop(state);
        if provider.kind == ProviderKind::LlamaCpp {
            return Destination::Edit(id.to_owned()).menu(&current);
        }
        if provider.kind == ProviderKind::Uzu {
            return self
                .mirai_menu(&current, &Destination::Edit(id.to_owned()), true)
                .await;
        }
        let served = self
            .served(&provider)
            .await
            .map_err(|error| format!("{error}; Edit agent sets a model by its ID"))?;
        Ok(choices(
            &current,
            "agents",
            &format!("{} · choose a model", agent.label),
            served
                .into_iter()
                .map(|m| {
                    let value = Action::UseModel {
                        agent: &agent.id,
                        model: &m.id,
                    }
                    .to_string();
                    listed_choice(value, m, &agent.model)
                })
                .collect(),
        ))
    }

    /// What follows saving a new connection no agent uses yet: the models it
    /// serves, to create an agent with one, as a ChatGPT account's sign-in
    /// offers them; a notice when they cannot be listed, the connection
    /// staying saved.
    pub(super) async fn after_connecting(
        &self,
        current: &SessionConfig,
        provider: &Provider,
    ) -> CommandResult {
        let title = "Connected · choose a model to create an agent";
        self.creation_choices(current, provider, title)
            .await
            .unwrap_or_else(|error| {
                unlisted(current, &provider.id, format!("Connection saved. {error}"))
            })
    }

    /// `/model`: the models the current agent's connection serves, or, given
    /// one's ID, that model for the current agent in this conversation, which
    /// keeps it (`conversation`). An ID is any the server serves, listed or
    /// not; a listing that fails leaves it to be typed.
    pub(super) async fn model(
        &self,
        kit: &RoomKit<SqliteStore>,
        mut state: tokio::sync::MutexGuard<'_, State>,
        current: SessionConfig,
        id: &str,
    ) -> Result<CommandResult, String> {
        if !id.is_empty() {
            return self
                .change_current(kit, &mut state, current, |state, agent| {
                    self.switch(state, agent, id)
                })
                .await;
        }
        let agent = state
            .running_agent(current.room.as_str(), current.agent.as_str())
            .ok_or("Configure an agent with /agents first")?;
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("Unknown provider")?
            .clone();
        // A listing reads a server: the other profile commands do not wait on it.
        drop(state);
        if provider.kind == ProviderKind::LlamaCpp {
            return Destination::Current.menu(&current);
        }
        if provider.kind == ProviderKind::Uzu {
            return self.mirai_menu(&current, &Destination::Current, true).await;
        }
        let served = self
            .served(&provider)
            .await
            .map_err(|error| format!("{error}; /model <ID> sets a model by its ID"))?;
        Ok(choices(
            &current,
            "model",
            &format!("Model · {} · {}", agent.label, provider.label),
            served
                .into_iter()
                .map(|m| listed_choice(m.id.clone(), m, &agent.model))
                .collect(),
        ))
    }
}

/// The choice that opens the form of a new agent on connection `id` with
/// no model, to type one its list does not show.
fn typed_model(id: &str) -> Choice {
    choice(
        Action::NewAgentOn {
            provider: id,
            model: "",
            typed: true,
        }
        .to_string(),
        "Type a model ID",
        "For a model this list does not show",
    )
}

/// What a listing of connection `id` that failed answers: `notice`, saying
/// why, and the one choice to type the model's ID.
fn unlisted(current: &SessionConfig, id: &str, notice: String) -> CommandResult {
    let conversation = current.room.as_str();
    CommandResult::Events(vec![
        Event::Notice {
            error: true,
            conversation: conversation.into(),
            text: notice,
        },
        Event::Choices {
            conversation: conversation.into(),
            command: "providers".into(),
            title: "No model list · type the model ID".into(),
            choices: vec![typed_model(id)],
        },
    ])
}

/// `served` as a choice of `value` for an agent, its `current` model marked.
fn listed_choice(value: String, served: Served, current: &str) -> Choice {
    let description = if served.id == current {
        "Current model".into()
    } else {
        served.capacity.map_or_else(
            || "Use this model".into(),
            |n| format!("Reported capacity: {n} tokens"),
        )
    };
    choice(value, served.name, description)
}
