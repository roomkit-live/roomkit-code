//! Confirmed profile removal without deleting room history or shared accounts.

use super::*;
use roomkit_tui_engine::CommandResult;
use ui::{Action, choice, choices};

pub(super) struct Pending {
    token: String,
    command: String,
    id: String,
    room: String,
    selected: String,
    revisions: store::Revisions,
    /// Deleting a global agent needs the global file unchanged.
    global: bool,
}

impl Profiles {
    /// Asks to confirm the deletion of connection or agent `id`, as
    /// `command` tells which. The confirmation holds for this view and for
    /// the profile files as they are now.
    pub(super) async fn delete(
        &self,
        command: &str,
        id: &str,
        current: SessionConfig,
    ) -> Result<CommandResult, String> {
        let mut state = self.state.lock().await;
        state.pending = None;
        state.pending_delete = None;
        state.reload_providers()?;
        state.reload_agents()?;
        let (label, description) = if command == "providers" {
            Self::provider_deletion(&state.store, id)?
        } else {
            agent_deletion(&state.store, id, &current)?
        };
        let token = uuid::Uuid::new_v4().to_string();
        let global = command == "agents" && state.store.scope(id) == Some(Scope::Global);
        state.pending_delete = Some(Pending {
            token: token.clone(),
            command: command.into(),
            id: id.into(),
            room: current.room.to_string(),
            selected: current.agent.to_string(),
            revisions: state.store.revisions(global),
            global,
        });
        // Both are read back by the command they are offered in.
        let cancel = if command == "agents" {
            Action::OpenAgent(id)
        } else {
            Action::OpenProvider(id)
        };
        let confirm = Action::ConfirmDelete {
            command,
            token: &token,
        };
        Ok(choices(
            &current,
            command,
            &format!("Delete {label} ({id})?"),
            vec![
                choice(cancel.to_string(), "Cancel", "Keep this profile"),
                choice(confirm.to_string(), "Delete", description),
            ],
        ))
    }

    /// The deletion the person confirmed with `token`, when it was asked
    /// in `current`'s view and the profiles did not change since.
    pub(super) async fn confirm_delete(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        command: &str,
        token: &str,
        current: SessionConfig,
    ) -> Result<CommandResult, String> {
        let mut state = self.state.lock().await;
        state.pending = None;
        let pending = state
            .pending_delete
            .take()
            .ok_or("Reopen the profile to confirm deletion")?;
        if pending.token != token
            || pending.command != command
            || pending.room != current.room.as_str()
            || pending.selected != current.agent.as_str()
        {
            return Err("This confirmation does not belong to the current view".into());
        }
        let _lease = state.store.edit_lease()?;
        state.reload_providers()?;
        state.reload_agents()?;
        // A provider's references are rechecked below, global agents
        // included; an agent's deletion needs the agent unchanged.
        if state.store.revisions(pending.global) != pending.revisions {
            return Err("Profiles changed; reopen the profile and confirm deletion again".into());
        }
        if command == "providers" {
            state.store.remove_provider(&pending.id)?;
            return Ok(ui::provider_choices(&state.store, &current));
        }
        self.remove_agent(kit, terminal, &mut state, &pending.id, current)
            .await
    }

    /// What deleting connection `id` is called and what it does.
    fn provider_deletion(store: &ProfileStore, id: &str) -> Result<(String, String), String> {
        let provider = store.provider(id).ok_or("Unknown provider")?;
        store.check_provider_references(id)?;
        let description = match provider.authentication.account() {
            Some((service, _)) => format!(
                "Remove this shared connection. The {} account stays connected; sign out separately from the account menu.",
                service.name()
            ),
            None => "Remove this shared connection and its stored API key, if any.".into(),
        };
        Ok((provider.label.clone(), description))
    }

    async fn remove_agent(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        state: &mut State,
        id: &str,
        mut current: SessionConfig,
    ) -> Result<CommandResult, String> {
        state.store.scope(id).ok_or("Unknown agent")?;
        if self.resources.tasks.agent_running(id) {
            return Err("Wait for the delegated task to finish before deleting its agent".into());
        }
        let remaining: Vec<String> = state
            .store
            .agents()
            .into_iter()
            .map(|(agent, _)| agent.id)
            .filter(|agent| agent != id)
            .collect();
        let selected = current.agent.as_str() == id;
        let next = if selected {
            remaining.first().cloned()
        } else {
            Some(current.agent.to_string()).filter(|selected| remaining.contains(selected))
        };
        let mut attached = false;
        let replacement = if selected {
            current.agent = ChannelId::new(next.as_deref().unwrap_or("code"))
                .map_err(|_| "Invalid agent ID")?;
            state.ensure_slot(kit, current.agent.as_str())?;
            attached = self.attach(kit, &current, terminal).await?;
            let unfitted = next
                .as_ref()
                .filter(|id| !state.tools.contains_key(*id) || state.outdated.contains(*id));
            match unfitted.and_then(|id| state.store.agent(id)) {
                Some(agent) => Some(match state.store.provider(&agent.provider) {
                    Some(provider) => self.assemble(&agent, provider).await,
                    None => Err("Configure the selected agent's provider with /agents".into()),
                }),
                None => None,
            }
        } else {
            None
        };

        let removed = state.remove_agent(id, next.as_deref());
        self.saved_or_detached(kit, &current, attached, removed)
            .await?;
        state.disable(id);
        if selected {
            state.setup_error = None;
            match replacement {
                Some(Ok((agent, tools))) => {
                    self.installed(kit, state, current.agent.as_str(), agent, tools)
                        .await?;
                }
                Some(Err(error)) => {
                    let id = current.agent.as_str();
                    if !self.resources.tasks.agent_running(id) {
                        state.disable_configuration(id);
                    }
                    state.outdated.insert(id.to_owned());
                    state.setup_error = Some(error);
                }
                None => {}
            }
            // The person confirmed the switch: the conversation designates
            // the agent that replaces the deleted one. Without one, or if
            // the record fails, it keeps the deleted agent, and opens with no
            // agent rather than with another.
            if next.is_some() {
                let _ = self.designate(kit, &current).await;
            }
        }
        self.settle_in(kit, state, &mut current).await;
        Ok(CommandResult::Switch(Box::new(current)))
    }
}

/// What deleting agent `id` is called and what it does, seen from
/// `current`'s view.
fn agent_deletion(
    store: &ProfileStore,
    id: &str,
    current: &SessionConfig,
) -> Result<(String, String), String> {
    let agent = store.agent(id).ok_or("Unknown agent")?;
    let others = store.agents();
    let next = if current.agent.as_str() != id {
        "The active agent stays selected.".into()
    } else if let Some((next, _)) = others.iter().find(|(a, _)| a.id != id) {
        format!("Switch to {} ({}).", next.label, next.id)
    } else {
        "Return to setup; add an agent to send new messages.".into()
    };
    let reach = if store.scope(id) == Some(Scope::Global) {
        "This global agent leaves every project. "
    } else {
        ""
    };
    Ok((
        agent.label.clone(),
        format!("{reach}Keep all conversation history. {next}"),
    ))
}

impl State {
    /// Leaves agent `id` without a configuration: its turns are refused
    /// until it is assembled again, as it is shown.
    pub(super) fn disable_configuration(&mut self, id: &str) {
        if let Some(slot) = self.slots.get(id) {
            slot.disable();
        }
        self.tools.remove(id);
        self.compositions.remove(id);
    }

    pub(super) fn disable(&mut self, id: &str) {
        self.disable_configuration(id);
        // What the conversations keep for it is read again when it is shown.
        self.running.retain(|(_, agent), _| agent != id);
        self.unfitted.retain(|(_, agent), _| agent != id);
    }
}
