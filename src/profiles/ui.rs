use roomkit_tui::protocol::{
    Choice, Command, Event, FieldKind, FormField, FormSpec, FormValues, Request, SearchSpec,
};
use roomkit_tui_engine::CommandResult;

use super::*;
use crate::providers::ProviderKind;

pub(super) struct Pending {
    room: String,
    form: FormSpec,
    target: Target,
    revisions: store::Revisions,
}
impl Pending {
    fn submitted(
        &self,
        store: &ProfileStore,
        room: &str,
        name: &str,
        form: &str,
        values: &FormValues,
    ) -> Result<Target, String> {
        if self.room != room || self.form.id != form || self.form.command != name {
            return Err("This form does not belong to the current view".into());
        }
        let fields = &self.form.fields;
        if values.len() != fields.len() || fields.iter().any(|f| values.get(&f.name).is_none()) {
            return Err("The form fields changed; cancel and reopen it".into());
        }
        if self.changed(store) {
            return Err("Profiles changed in another instance; reopen the form".into());
        }
        Ok(self.target.clone())
    }

    // A background refresh can advance the in-memory documents while the
    // editor is open. A full-profile edit still belongs to the old revision.
    fn changed(&self, store: &ProfileStore) -> bool {
        match &self.target {
            Target::Agent(_) | Target::Generation { .. } => self.revisions.agents_changed(store),
            Target::VoiceProvider(_) | Target::Provider(_) | Target::Subscription { .. } => {
                self.revisions.providers_changed(store)
            }
            Target::ReasoningBudget { .. }
            | Target::LocalContext { .. }
            | Target::GoogleProject { .. } => false,
        }
    }
}
struct AgentEdit<'a> {
    original: Option<&'a str>,
    values: &'a FormValues,
    gguf: Option<String>,
    inherit_context: bool,
    inherit_effort: bool,
}

impl<'a> AgentEdit<'a> {
    fn new(original: Option<&'a str>, values: &'a FormValues, form: &FormSpec) -> Self {
        let unchanged = |name: &str| {
            form.fields
                .iter()
                .find(|f| f.name == name)
                .is_some_and(|f| Some(f.value.as_str()) == values.get(name))
        };
        let switched = !unchanged("model") || !unchanged("provider");
        Self {
            original,
            values,
            gguf: generation::profile_model(form, values),
            inherit_context: switched && unchanged("context"),
            inherit_effort: switched && unchanged("effort"),
        }
    }
}

#[derive(Clone)]
enum Target {
    Provider(Option<String>),
    VoiceProvider(uuid::Uuid),
    /// A subscription's connection with a pasted key, new or `original`.
    Subscription {
        subscription: &'static super::subscriptions::Subscription,
        original: Option<String>,
    },
    Agent(Option<String>),
    GoogleProject {
        account: String,
    },
    ReasoningBudget {
        agent: String,
        provider: String,
        model: String,
    },
    Generation {
        agent: String,
        provider: String,
        model: String,
    },
    LocalContext {
        agent: String,
        provider: String,
    },
}

pub(super) fn choice(
    value: impl Into<String>,
    label: impl Into<String>,
    description: impl Into<String>,
) -> Choice {
    Choice::new(value, label).with_description(description)
}
pub(super) fn field(
    name: &str,
    label: &str,
    value: impl Into<String>,
    help: &str,
    required: bool,
    kind: FieldKind,
) -> FormField {
    let field = FormField::new(name, label, kind)
        .with_value(value)
        .with_help(help);
    if required { field.required() } else { field }
}
pub(super) fn choices(
    current: &SessionConfig,
    command: &str,
    title: &str,
    choices: Vec<Choice>,
) -> CommandResult {
    CommandResult::Events(vec![Event::Choices {
        conversation: current.room.as_str().into(),
        command: command.into(),
        title: title.into(),
        choices,
    }])
}

mod action;
pub(super) mod downloads;
mod effort;
mod forms;
mod generation;
mod google;
pub(in crate::profiles) mod local;
mod local_context;
mod marketplace;
mod menus;
mod parse;

pub(super) use action::Action;
use forms::*;
pub(super) use menus::provider_choices;
use menus::*;
pub(super) use parse::value;
use parse::*;

impl Profiles {
    // A command can await a provider, a model catalogue, or a full agent switch.
    // Box the dispatch future so callers do not carry its largest branch on their stack.
    pub fn handle<'a>(
        &'a self,
        kit: &'a RoomKit<SqliteStore>,
        terminal: &'a ChannelId,
        request: Request,
        current: SessionConfig,
    ) -> impl Future<Output = Result<CommandResult, String>> + 'a {
        Box::pin(async move {
            match request.command {
                Command::Search {
                    name,
                    search,
                    query,
                } => {
                    let choices = if name == "agents"
                        && let Some(form) = search.strip_prefix("profile-models ")
                    {
                        self.editor_models(current.room.as_str(), form, &query)
                            .await?
                    } else if let Some(args) = search.strip_prefix("gguf ") {
                        local::search(&name, args, &query).await?
                    } else {
                        return Err("Unknown search".into());
                    };
                    Ok(CommandResult::Events(vec![Event::SearchResults {
                        conversation: current.room.as_str().into(),
                        request: request.id,
                        search: search.into(),
                        choices,
                    }]))
                }
                Command::Invoke { name, arguments } => {
                    if let Some(args) = arguments.strip_prefix("gguf ") {
                        return self.local_action(kit, current, &name, args).await;
                    }
                    if let Some(args) = arguments.strip_prefix("mirai ") {
                        return self.mirai_action(kit, current, &name, args).await;
                    }
                    if name == "models" {
                        return self.marketplace(current, &arguments).await;
                    }
                    let action = Action::parse(&name, &arguments)?;
                    self.invoke(kit, terminal, action, current).await
                }
                Command::SubmitForm { name, form, values }
                    if name == "providers" && crate::accounts::callback_form_id(&form) =>
                {
                    self.accounts
                        .submit_callback(current.room.as_str(), &form, &values)
                        .await
                }
                Command::SubmitForm { name, form, values } => {
                    self.submit(kit, terminal, (&name, &form), &values, current)
                        .await
                }
                _ => Err("Unsupported profile request".into()),
            }
        })
    }

    /// Does what `action` asks when it is one that takes the profiles' lock
    /// itself, or reaches a service before it does; none for the others.
    async fn unlocked(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        action: Action<'_>,
        current: &SessionConfig,
    ) -> Option<Result<CommandResult, String>> {
        let room = current.room.as_str();
        Some(match action {
            Action::Effort(argument) => self.effort(kit, current, argument).await,
            Action::Delete { command, id } => self.delete(command, id, current.clone()).await,
            Action::ConfirmDelete { command, token } => {
                self.confirm_delete(kit, terminal, command, token, current.clone())
                    .await
            }
            Action::Account(
                crate::accounts::Service::ChatGpt,
                crate::accounts::Action::Use(account),
            ) => self.use_chatgpt(current, account).await,
            Action::Account(
                crate::accounts::Service::Google,
                crate::accounts::Action::Use(account),
            ) => self.google_project_form(current, account).await,
            Action::Account(service, account_action) => {
                self.state.lock().await.pending = None;
                self.accounts.handle(room, service, account_action).await
            }
            _ => return None,
        })
    }

    /// Does what `action` asks in `current`'s conversation.
    async fn invoke(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        action: Action<'_>,
        current: SessionConfig,
    ) -> Result<CommandResult, String> {
        if self.resources.tasks.root_of(current.room.as_str()) != current.room.as_str()
            && action.requires_parent_conversation()
        {
            return Err("Return to the parent conversation before editing agents".into());
        }
        if let Some(done) = self.unlocked(kit, terminal, action, &current).await {
            return done;
        }
        let mut state = self.state.lock().await;
        let _edit_lease = action
            .mutates()
            .then(|| state.store.edit_lease())
            .transpose()?;
        state.pending = None;
        // Refresh shared connections only when opening a menu/form,
        // never just before saving an older form's revision.
        self.reread(kit, &mut state).await?;
        let provider = |state: &State, id: &str| {
            let found = state.store.provider(id);
            found.cloned().ok_or("Unknown provider")
        };
        match action {
            Action::Effort(_)
            | Action::Delete { .. }
            | Action::ConfirmDelete { .. }
            | Action::Account(..) => {
                Err("Unknown profile action; reopen /providers or /agents".into())
            }
            Action::Model(id) => self.model(kit, state, current, id).await,
            Action::Providers => Ok(provider_choices(&state.store, &current)),
            Action::OpenProvider { id, edit } => {
                self.open_provider(state, &current, id, edit).await
            }
            Action::AddOpenAi => {
                api_key_provider_form(&mut state, &current, Target::Provider(None))
            }
            Action::AddVoiceProvider(menu) => {
                api_key_provider_form(&mut state, &current, Target::VoiceProvider(menu))
            }
            Action::AddProvider => connection_form(&mut state, &current, None),
            Action::EditProvider(id) => connection_form(&mut state, &current, Some(id)),
            Action::AddSubscription(id) => subscription_form(&mut state, &current, id),
            Action::TestProvider(id) => {
                let provider = provider(&state, id)?;
                // A listing reads a server: no profile command waits on it.
                drop(state);
                let title = "Connection successful · choose a model to create an agent";
                self.creation_choices(&current, &provider, title).await
            }
            Action::NewAgentOn {
                provider,
                model,
                typed,
            } => {
                let reported = self.reported(provider, model);
                let on = (provider, model, reported);
                new_agent_form(&self.uzu, &mut state, &current, on, typed).await
            }
            Action::Agents => Ok(agent_choices(&state.store, &current)),
            Action::NewAgent(id) => self.new_agent(state, current, id).await,
            Action::AgentModels(id) => self.agent_models(state, current, id).await,
            Action::UseModel { agent: id, model } => {
                let mut agent = state.store.agent(id).ok_or("Unknown agent")?;
                if !listable(model) {
                    return Err("Invalid agent/model selection".into());
                }
                self.switch(&state, &mut agent, model);
                edit_agent_form(&self.uzu, &mut state, &current, Some(&agent)).await
            }
            Action::OpenAgent(id) => {
                let agent = state.store.agent(id).ok_or("Unknown agent")?;
                let connection = state
                    .store
                    .provider(&agent.provider)
                    .map_or("Unavailable connection", |p| p.label.as_str());
                Ok(agent_menu(&current, id, &agent, connection))
            }
            Action::AddAgent => edit_agent_form(&self.uzu, &mut state, &current, None).await,
            Action::EditAgent(id) => {
                let agent = state.store.agent(id).ok_or("Unknown agent")?;
                edit_agent_form(&self.uzu, &mut state, &current, Some(&agent)).await
            }
            Action::SelectAgent(id) => self.select(kit, terminal, &mut state, current, id).await,
        }
    }

    /// `/agents select:<id>`: makes agent `id` the one `current`'s
    /// conversation designates and its view shows.
    async fn select(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        state: &mut State,
        current: SessionConfig,
        id: &str,
    ) -> Result<CommandResult, String> {
        let agent = state.store.agent(id).ok_or("Unknown agent")?.clone();
        let provider = state
            .store
            .provider(&agent.provider)
            .ok_or("Unknown provider")?;
        let (runtime, tools) = self.assemble(&agent, provider).await?;
        state.runtime.ensure_slot(kit, id)?;
        let mut next = current;
        next.agent = ChannelId::new(id).map_err(|_| "Invalid agent ID")?;
        let attached = self.attach(kit, &next, terminal).await?;
        let selected = state.store.select_agent(id);
        self.saved_or_detached(kit, &next, attached, selected)
            .await?;
        self.installed(kit, state, id, runtime, tools).await?;
        // Last: a selection that fails before leaves the
        // conversation with the agent its view still shows.
        self.designate(kit, &next).await?;
        self.settle_in(kit, state, &mut next).await;
        Ok(CommandResult::Switch(Box::new(next)))
    }

    /// Saves the form `form` of command `name`, submitted with `values`:
    /// the one this view opened, checked against what it asked.
    async fn submit(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        (name, form): (&str, &str),
        values: &FormValues,
        mut next: SessionConfig,
    ) -> Result<CommandResult, String> {
        let mut state = self.state.lock().await;
        let edit_lease = state.store.edit_lease()?;
        let Some(PendingUi::Profile(pending)) = &state.pending else {
            return Err("This form is no longer open".into());
        };
        let target = pending.submitted(&state.store, next.room.as_str(), name, form, values)?;
        let mut created = None;
        match &target {
            Target::ReasoningBudget {
                agent,
                provider,
                model,
            } => {
                let result = self
                    .save_effort_budget(
                        kit,
                        &mut state,
                        next,
                        (agent, provider, model),
                        value(values, "budget"),
                    )
                    .await?;
                state.pending = None;
                return Ok(result);
            }
            Target::Generation {
                agent,
                provider,
                model,
            } => {
                let profile = generation::edit(&mut state, agent, provider, model, values)?;
                self.update_configuration(kit, &mut state, &profile).await?;
            }
            Target::LocalContext { agent, provider } => {
                self.save_local_context(
                    kit,
                    &mut state,
                    &next,
                    agent,
                    provider,
                    value(values, "context"),
                )
                .await?;
            }
            Target::GoogleProject { account } => {
                state.reload_providers()?;
                let profile =
                    self.google_connection(&state, account, value(values, "project").trim())?;
                self.save_connection(kit, &mut state, &next, profile.clone())
                    .await?;
                created = Some(profile);
            }
            Target::VoiceProvider(menu) => {
                return self
                    .save_voice_connection(kit, &mut state, &next, values, *menu)
                    .await;
            }
            Target::Provider(original) => {
                let profile = parse_provider(values, original.as_deref(), &state.store)?;
                created = original.is_none().then(|| profile.clone());
                self.save_connection(kit, &mut state, &next, profile)
                    .await?;
            }
            Target::Subscription {
                subscription,
                original,
            } => {
                let original = original.as_deref();
                let profile =
                    super::subscription_form::parse(values, subscription, original, &state)?;
                created = original.is_none().then(|| profile.clone());
                self.save_connection(kit, &mut state, &next, profile)
                    .await?;
            }
            Target::Agent(original) => {
                let edit = AgentEdit::new(original.as_deref(), values, &pending.form);
                self.save_agent_form(kit, terminal, &mut state, &mut next, edit)
                    .await?;
            }
        }
        state.pending = None;
        // A new connection the current agent does not use offers its
        // models; one it uses, recreated, refreshes its view.
        if let Some(provider) = created.filter(|p| {
            matches!(target, Target::GoogleProject { .. })
                || state
                    .store
                    .agent(next.agent.as_str())
                    .is_none_or(|a| a.provider != p.id)
        }) {
            // The edit is committed. Only this view may receive its listing.
            state.pending = Some(PendingUi::ProviderModels(form.to_owned()));
            drop(edit_lease);
            drop(state);
            let result = self.after_connecting(&next, &provider).await;
            return Ok(self.finish_form_result(form, result).await);
        }
        self.settle_in(kit, &mut state, &mut next).await;
        Ok(CommandResult::Switch(Box::new(next)))
    }

    async fn save_voice_connection(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &SessionConfig,
        values: &FormValues,
        menu: uuid::Uuid,
    ) -> Result<CommandResult, String> {
        let provider = parse_provider(values, None, &state.store)?;
        crate::voice::check_connection(&provider)?;
        let action = choice(
            format!("settings:{menu}:saved:{}", provider.id),
            format!("Use {}", provider.label),
            "Continue setting up the voice agent",
        );
        self.save_connection(kit, state, current, provider).await?;
        state.pending = None;
        Ok(choices(
            current,
            "voice",
            "Provider connection saved",
            vec![action],
        ))
    }

    /// A slow lookup may update the screen while its originating view
    /// still owns the token. A connection edit has already reached disk.
    async fn finish_form_result(&self, form: &str, result: CommandResult) -> CommandResult {
        let mut state = self.state.lock().await;
        let owner = state.pending.take_if(|pending| match pending {
            PendingUi::Profile(p) => p.form.id == form,
            PendingUi::ProviderModels(id) => id == form,
            _ => false,
        });
        if owner.is_some() {
            result
        } else {
            CommandResult::Events(Vec::new())
        }
    }

    /// Saves the agent an agent form describes, `original` when it edits
    /// one, and makes it the agent `next` shows.
    async fn save_agent_form(
        &self,
        kit: &RoomKit<SqliteStore>,
        terminal: &ChannelId,
        state: &mut State,
        next: &mut SessionConfig,
        edit: AgentEdit<'_>,
    ) -> Result<(), String> {
        // A provider may have been deleted while this form was open.
        state.reload_providers()?;
        let before = edit
            .original
            .and_then(|id| state.store.agent(id))
            .map(|agent| conversation::own(&agent));
        let (mut profile, scope) = parse_agent(
            edit.values,
            edit.original,
            edit.gguf.as_deref(),
            &state.store,
        )?;
        self.model_defaults(
            state,
            &mut profile,
            edit.inherit_context,
            edit.inherit_effort,
        );
        let saved = conversation::own(&profile);
        let provider = state
            .store
            .provider(&profile.provider)
            .ok_or("Unknown provider")?;
        let (runtime, tools) = self.assemble(&profile, provider).await?;
        state.runtime.ensure_slot(kit, &profile.id)?;
        next.agent = ChannelId::new(&profile.id).map_err(|_| "Invalid agent ID")?;
        let attached = self.attach(kit, next, terminal).await?;
        let written = state.save_agent(profile, scope);
        self.saved_or_detached(kit, next, attached, written).await?;
        self.installed(kit, state, next.agent.as_str(), runtime, tools)
            .await?;
        self.designate(kit, next).await?;
        // A model or an effort set in the form is also that of
        // the conversation it is saved from: the person set it
        // here. The agent's other conversations keep theirs.
        if before.as_ref() != Some(&saved) {
            self.adopt(kit, state, next, saved).await?;
        }
        Ok(())
    }

    /// `/providers chatgpt-use:<account>`: saves the connection of ChatGPT
    /// account `id`, then offers its models. The account's service lists
    /// them before the profiles are locked: a service that does not answer
    /// holds back neither the sidebar nor the other profile commands.
    async fn use_chatgpt(
        &self,
        current: &SessionConfig,
        id: &str,
    ) -> Result<CommandResult, String> {
        let account = self
            .accounts
            .auth
            .accounts()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or("Unknown ChatGPT account")?;
        let models = self
            .accounts
            .auth
            .models(id)
            .await
            .map_err(|e| e.to_string())?;
        if models.is_empty() {
            return Err("This ChatGPT account returned no available models".into());
        }
        let provider_id = format!("chatgpt-{id}");
        let chatgpt = &super::subscriptions::CHATGPT;
        let email = account.email.as_deref().unwrap_or("Account");
        let provider = Provider {
            subscription: None,
            kind: chatgpt.kind,
            id: provider_id.clone(),
            label: format!("ChatGPT · {}", email.chars().take(80).collect::<String>()),
            base_url: chatgpt.base_url.into(),
            authentication: Authentication::ChatGpt { account: id.into() },
            llama_binary: None,
            timeout_seconds: 600,
        };
        provider.validate()?;
        {
            let mut state = self.state.lock().await;
            state.pending = None;
            let _edit_lease = state.store.edit_lease()?;
            state.reload_providers()?;
            state.reload_agents()?;
            if let Some(existing) = state.store.provider(&provider_id) {
                if !matches!(&existing.authentication, Authentication::ChatGpt { account } if account == id)
                    || existing.kind != provider.kind
                    || existing.base_url != provider.base_url
                {
                    return Err("This connection ID already belongs to another provider".into());
                }
            } else {
                state.store.save_provider(provider)?;
            }
        }
        self.accounts.close().await;
        Ok(choices(
            current,
            "providers",
            "ChatGPT models · choose one to create an agent",
            models
                .into_iter()
                .map(|m| {
                    let on = Action::NewAgentOn {
                        provider: &provider_id,
                        model: &m.id,
                        typed: false,
                    };
                    choice(on.to_string(), m.name, m.id)
                })
                .collect(),
        ))
    }

    /// Saves a connection, reinstalling the agents that use it.
    async fn save_connection(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &SessionConfig,
        profile: Provider,
    ) -> Result<(), String> {
        profile.check_credential_transport()?;
        let runtime = if let Some(agent) = state
            .store
            .agent(current.agent.as_str())
            .filter(|a| a.provider == profile.id)
        {
            Some(self.assemble(&agent, &profile).await?)
        } else {
            None
        };
        let connection = profile.id.clone();
        state.store.save_provider(profile)?;
        if let Some((agent, tools)) = runtime {
            self.installed(kit, state, current.agent.as_str(), agent, tools)
                .await?;
        }
        // The other agents on this connection hold its previous key and
        // endpoint.
        self.reinstall_others(kit, state, current.agent.as_str(), |agent| {
            agent.provider == connection
        })
        .await;
        Ok(())
    }
}
