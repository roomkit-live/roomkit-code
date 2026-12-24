//! The forms of connections and agents: opening one, and reading what it
//! was submitted with.
use super::*;

impl Profiles {
    /// Look up the provider currently selected in an open agent draft without replacing that form.
    pub(super) async fn editor_models(
        &self,
        room: &str,
        form: &str,
        provider: &str,
    ) -> Result<Vec<Choice>, String> {
        let connection = {
            let state = self.state.lock().await;
            let Some(PendingUi::Profile(pending)) = &state.pending else {
                return Err("Reopen the agent editor".into());
            };
            let offered = pending.form.fields.iter().find(|f| f.name == "provider").is_some_and(|f|
                matches!(&f.kind, FieldKind::Choice { choices } if choices.iter().any(|c| c.value == provider)));
            if pending.room != room
                || pending.form.id.as_str() != form
                || !matches!(pending.target, Target::Agent(_))
                || !offered
            {
                return Err("Choose a connection in the current agent editor".into());
            }
            state
                .store
                .provider(provider)
                .cloned()
                .ok_or("Unknown provider")?
        };
        self.model_options(&connection).await
    }

    /// Open a connection’s actions or the appropriate editor for a direct catalogue click.
    pub(super) async fn open_provider(
        &self,
        mut state: tokio::sync::MutexGuard<'_, State>,
        current: &SessionConfig,
        id: &str,
        edit: bool,
    ) -> Result<CommandResult, String> {
        let profile = state.store.provider(id).ok_or("Unknown provider")?;
        if !edit {
            return Ok(provider_menu(current, id, profile));
        }
        if let Some((service, account)) = profile.authentication.account() {
            let account = account.to_owned();
            drop(state);
            self.accounts
                .handle(
                    current.room.as_str(),
                    service,
                    crate::accounts::Action::Account(&account),
                )
                .await
        } else {
            connection_form(&mut state, current, id)
        }
    }
}

pub(super) fn new_connection_form(
    state: &mut State,
    current: &SessionConfig,
    api_only: bool,
) -> Result<CommandResult, String> {
    state.store.providers().check_room()?;
    let form = provider_form(None, uuid::Uuid::new_v4().to_string(), api_only);
    Ok(open_form(
        state,
        current,
        form,
        Target::Connection(ConnectionForm::General(None)),
    ))
}

pub(super) fn connection_form(
    state: &mut State,
    current: &SessionConfig,
    id: &str,
) -> Result<CommandResult, String> {
    let existing = state.store.provider(id).ok_or("Unknown provider")?.clone();
    if let Some((service, _)) = existing.authentication.account() {
        return Err(managed_account(service));
    }
    let form_id = uuid::Uuid::new_v4().to_string();
    let (form, target) = match existing.subscription() {
        Some(subscription) => (
            super::subscription_form::form(subscription, Some(&existing), form_id),
            Target::Connection(ConnectionForm::Subscription {
                subscription,
                original: Some(existing.id.clone()),
            }),
        ),
        None => (
            provider_form(Some(&existing), form_id, false),
            Target::Connection(ConnectionForm::General(Some(existing.id.clone()))),
        ),
    };
    Ok(open_form(state, current, form, target))
}

pub(super) fn local_provider_form(
    state: &mut State,
    current: &SessionConfig,
    kind: ProviderKind,
) -> Result<CommandResult, String> {
    state.store.providers().check_room()?;
    let llama = kind == ProviderKind::LlamaCpp;
    let name = if llama { "llama.cpp" } else { "Uzu" };
    let mut fields = vec![field(
        "label",
        "Name",
        name,
        "Name shown when choosing a connection for an agent",
        true,
        FieldKind::Text,
    )];
    if llama {
        fields.push(llama_binary_field(None));
    }
    let format = if llama { "GGUF" } else { "Mirai" };
    let form = FormSpec::new(uuid::Uuid::new_v4().to_string(), "providers", format!("Set up {name}"), fields)
        .with_description(format!("Save this connection to choose an installed {format} model or browse the model library. Your prompts are processed on this computer."));
    Ok(open_form(
        state,
        current,
        form,
        Target::Connection(ConnectionForm::NewLocal(kind)),
    ))
}

fn llama_binary_field(path: Option<&std::path::Path>) -> FormField {
    FormField::new("llama_binary", "llama-server executable", FieldKind::Text)
        .with_value(path.and_then(std::path::Path::to_str).unwrap_or_default())
        .with_help("Leave empty for the default runtime, or enter the path to your llama-server executable.")
}

/// Create a key-based connection from the provider menu or the voice agent editor.
pub(super) fn api_key_provider_form(
    state: &mut State,
    current: &SessionConfig,
    target: Target,
) -> Result<CommandResult, String> {
    state.store.providers().check_room()?;
    let voice = matches!(target, Target::VoiceProvider(_));
    let preset = Provider {
        id: uuid::Uuid::new_v4().to_string(),
        label: if voice { "Voice API" } else { "OpenAI API" }.into(),
        kind: ProviderKind::OpenAiApi,
        subscription: None,
        base_url: if voice {
            ""
        } else {
            ProviderKind::OpenAiApi.info().default_url
        }
        .into(),
        authentication: Authentication::Stored { key: String::new() },
        llama_binary: None,
        timeout_seconds: 600,
    };
    let mut form = provider_form(Some(&preset), uuid::Uuid::new_v4().to_string(), true)
        .with_description("Enter your OpenAI API key and save with Ctrl+S.");
    form.title = "OpenAI API connection".into();
    if voice {
        form.title = "Voice API connection".into();
        form.description = "Choose the provider type, name the connection and enter its API key. Leave the URL empty for the official endpoint.".into();
        if let Some(field) = form.fields.iter_mut().find(|field| field.name == "kind")
            && let FieldKind::Choice { choices } = &mut field.kind
        {
            choices.retain(|c| matches!(c.value.as_str(), "openai-api" | "openai" | "gemini"));
        }
    } else {
        form.fields.sort_by_key(|field| field.name != "key");
    }
    Ok(open_form(state, current, form, target))
}

/// Opens the form of a new connection to subscription `id`, one whose
/// credential is a pasted key.
pub(super) fn subscription_form(
    state: &mut State,
    current: &SessionConfig,
    id: &str,
) -> Result<CommandResult, String> {
    let subscription = super::subscriptions::find(id)
        .filter(|s| matches!(s.credential, super::subscriptions::Credential::Key { .. }))
        .ok_or("Unknown subscription")?;
    state.store.providers().check_room()?;
    let target = Target::Connection(ConnectionForm::Subscription {
        subscription,
        original: None,
    });
    let form = super::subscription_form::form(subscription, None, uuid::Uuid::new_v4().to_string());
    Ok(open_form(state, current, form, target))
}

/// Opens the form of a new agent on a connection's `model`, with the
/// capacity its server reported for it: a listed model, or one to type
/// when `typed`.
pub(super) async fn new_agent_form(
    models: &crate::providers::uzu::Models,
    state: &mut State,
    current: &SessionConfig,
    (provider, model, reported): (&str, &str, Option<u64>),
    typed: bool,
) -> Result<CommandResult, String> {
    if !state.store.providers().profiles.contains_key(provider)
        || model.is_empty() != typed
        || !(model.is_empty() || listable(model))
    {
        return Err("Invalid provider/model selection".into());
    }
    let on = Some((provider, model, reported));
    let form = agent_form(
        models,
        None,
        &state.store,
        uuid::Uuid::new_v4().to_string(),
        on,
    )
    .await?;
    Ok(open_form(state, current, form, Target::Agent(None)))
}

/// Opens an agent's form: a new one, or `existing`'s.
pub(super) async fn edit_agent_form(
    models: &crate::providers::uzu::Models,
    state: &mut State,
    current: &SessionConfig,
    existing: Option<&Agent>,
) -> Result<CommandResult, String> {
    let target = Target::Agent(existing.map(|agent| agent.id.clone()));
    let form = agent_form(
        models,
        existing,
        &state.store,
        uuid::Uuid::new_v4().to_string(),
        None,
    )
    .await?;
    Ok(open_form(state, current, form, target))
}

pub(super) fn open_form(
    state: &mut State,
    current: &SessionConfig,
    form: FormSpec,
    target: Target,
) -> CommandResult {
    state.pending = Some(PendingUi::Profile(Pending {
        room: current.room.to_string(),
        form: form.clone(),
        target,
        revisions: state.store.revisions(true),
    }));
    CommandResult::Events(vec![Event::Form {
        conversation: current.room.as_str().into(),
        form,
    }])
}

/// Whether a choice's `model` may preset a form: an ID a saved agent may
/// carry, whatever sent it.
pub(super) fn listable(model: &str) -> bool {
    !model.trim().is_empty() && model.len() <= 256 && !model.chars().any(char::is_control)
}

fn provider_type(kind: ProviderKind, api_only: bool) -> FormField {
    field(
        "kind",
        "Provider type",
        kind.info().id,
        "The API protocol this connection uses",
        true,
        FieldKind::Choice {
            choices: <ProviderKind as clap::ValueEnum>::value_variants()
                .iter()
                .filter(|candidate| !api_only || !candidate.is_local())
                .filter(|&&candidate| {
                    candidate != ProviderKind::Uzu
                        || candidate == kind
                        || crate::providers::uzu::check_platform().is_ok()
                })
                .map(|candidate| {
                    let info = candidate.info();
                    choice(info.id, info.label, info.help)
                })
                .collect(),
        },
    )
}

pub(super) fn provider_form(existing: Option<&Provider>, id: String, api_only: bool) -> FormSpec {
    let default = Provider {
        subscription: None,
        kind: ProviderKind::OpenAi,
        id: uuid::Uuid::new_v4().to_string(),
        label: "New provider".into(),
        base_url: String::new(),
        authentication: Authentication::None,
        llama_binary: None,
        timeout_seconds: 600,
    };
    let p = existing.unwrap_or(&default);
    let (auth, variable) = match &p.authentication {
        Authentication::ChatGpt { .. } | Authentication::Google { .. } => ("none", ""),
        Authentication::None => ("none", ""),
        Authentication::Stored { .. } => ("stored", ""),
        Authentication::Environment { variable } => ("environment", variable.as_str()),
    };
    let mut form = FormSpec::new(
        id,
        "providers",
        "Provider connection",
        vec![
            field(
                "id",
                "ID",
                &p.id,
                "Stable ID; existing profiles cannot be renamed",
                true,
                FieldKind::Text,
            ),
            field(
                "label",
                "Name",
                &p.label,
                "Display name for this connection",
                true,
                FieldKind::Text,
            ),
            provider_type(p.kind, api_only),
            field(
                "url",
                "API base URL",
                &p.base_url,
                if api_only {
                    "Enter the base URL for a compatible server, or leave empty for the official provider endpoint."
                } else {
                    "OpenAI API, Gemini, Anthropic and OpenRouter have default endpoints. For OpenAI-compatible servers, enter the API base URL. Leave empty for local providers."
                },
                false,
                FieldKind::Text,
            ),
            field(
                "auth",
                "Authentication",
                auth,
                "Choose no authentication, a local stored key, or an environment variable",
                true,
                FieldKind::Choice {
                    choices: vec![
                        choice("none", "No key", ""),
                        choice("stored", "Stored API key", ""),
                        choice("environment", "Environment variable", ""),
                    ],
                },
            ),
            field(
                "key",
                "API key",
                "",
                "Masked; empty keeps the existing stored key. Changing auth mode clears it",
                false,
                FieldKind::Secret,
            ),
            field(
                "variable",
                "Environment variable",
                variable,
                "Used only with environment authentication; e.g. MY_PROVIDER_API_KEY",
                false,
                FieldKind::Text,
            ),
            field(
                "timeout",
                "Timeout (seconds)",
                p.timeout_seconds.to_string(),
                "Maximum duration of one model request (1–86400)",
                true,
                FieldKind::Text,
            ),
        ],
    );
    if (!api_only && existing.is_none()) || p.kind == ProviderKind::LlamaCpp {
        form.fields
            .push(llama_binary_field(p.llama_binary.as_deref()));
    }
    form
}

async fn agent_form(
    models: &crate::providers::uzu::Models,
    existing: Option<&Agent>,
    store: &ProfileStore,
    id: String,
    preset: Option<(&str, &str, Option<u64>)>,
) -> Result<FormSpec, String> {
    if store.providers().profiles.is_empty() {
        return Err("Add a connection with /providers first".into());
    }
    let (connection, model) = existing
        .map(|a| (a.provider.as_str(), a.model.as_str()))
        .or_else(|| preset.map(|(p, m, _)| (p, m)))
        .unwrap_or_default();
    let uzu = store
        .provider(connection)
        .is_some_and(|p| p.kind == ProviderKind::Uzu);
    let caps = if uzu && !model.is_empty() {
        models.model_capabilities(model).await.ok()
    } else {
        None
    };
    let first_agent = existing.is_none() && store.agents().is_empty() && !model.is_empty();
    let default = Agent {
        global: false,
        id: uuid::Uuid::new_v4().to_string(),
        label: if first_agent {
            "Project assistant"
        } else {
            "New agent"
        }
        .into(),
        provider: preset.map_or("", |p| p.0).into(),
        model: preset.map_or("", |p| p.1).into(),
        reasoning_effort: None,
        vision: false,
        skills: Vec::new(),
        mcp: BTreeMap::new(),
        context_window: preset.and_then(|p| p.2),
        max_output_tokens: None,
        thinking_budget: None,
        llama_generation: BTreeMap::new(),
        description: String::new(),
        delegate_when: String::new(),
        instructions: String::new(),
        tools: if caps.as_ref().is_some_and(|c| !c.tools()) {
            Vec::new()
        } else {
            DEFAULT_TOOL_IDS.iter().map(|s| (*s).into()).collect()
        },
    };
    let a = existing.unwrap_or(&default);
    let mut fields = agent_identity_fields(a, store);
    let llama_cpp = store.uses_llama_cpp(a);
    if llama_cpp {
        fields.extend(generation::fields(a));
    }
    fields.extend(generation_fields(a, store, caps.as_ref()));
    let scope = existing
        .and_then(|agent| store.scope(&agent.id))
        .unwrap_or(Scope::Global);
    fields.extend(
        agent_settings_fields(a, scope, llama_cpp)
            .into_iter()
            .filter(|f| !uzu || f.name != "vision"),
    );

    let form = FormSpec::new(
        id,
        "agents",
        if uzu {
            "Agent profile · Local Uzu"
        } else {
            "Agent profile · save and select"
        },
        fields,
    );
    Ok(if first_agent {
        form.with_description("Your model is selected. Save to start chatting. You can change the name, instructions and tools later.")
    } else {
        form
    })
}

fn agent_identity_fields(a: &Agent, store: &ProfileStore) -> Vec<FormField> {
    vec![
        field(
            "id",
            "ID",
            &a.id,
            "Stable author identity in history; existing profiles cannot be renamed",
            true,
            FieldKind::Text,
        ),
        field(
            "label",
            "Name",
            &a.label,
            "Name shown above this agent's messages",
            true,
            FieldKind::Text,
        ),
        field(
            "provider",
            "Provider",
            &a.provider,
            "Connection shared with other agents",
            true,
            FieldKind::Choice {
                choices: store
                    .providers()
                    .profiles
                    .values()
                    .map(|p| choice(&p.id, &p.label, ""))
                    .collect(),
            },
        ),
        field(
            "model",
            "Model",
            &a.model,
            if store.uses_llama_cpp(a) && !a.model.is_empty() {
                "GGUF settings below apply to the model shown when this form opened. Use Change model to select another GGUF and edit its settings."
            } else {
                "Exact served model ID; /providers offers connection testing and discovery"
            },
            true,
            FieldKind::Text,
        ),
        field(
            "context",
            "Context capacity",
            a.context_window.map_or_else(String::new, |n| n.to_string()),
            if store
                .provider(&a.provider)
                .is_some_and(|p| p.kind == ProviderKind::Uzu)
            {
                "Tokens to allocate in Uzu. Empty uses the engine recommendation. Windows above the speculative decoder limit use the main model alone."
            } else {
                "Effective server capacity in tokens; empty means unknown"
            },
            false,
            FieldKind::Text,
        ),
    ]
}

fn agent_settings_fields(a: &Agent, scope: Scope, llama_cpp: bool) -> [FormField; 6] {
    [
        field(
            "description",
            "Description",
            &a.description,
            "A short introduction for other agents, e.g. End-to-end test developer specializing in Playwright",
            false,
            FieldKind::Multiline,
        ),
        field(
            "delegate_when",
            "When to delegate",
            &a.delegate_when,
            "Tasks to hand to this agent, e.g. Writing browser tests or investigating flaky E2E runs",
            false,
            FieldKind::Multiline,
        ),
        field(
            "instructions",
            "Instructions",
            &a.instructions,
            "Additional instructions for this agent; Alt+Enter inserts a line break",
            false,
            FieldKind::Multiline,
        ),
        field(
            "tools",
            "Tools",
            a.tools.join(", "),
            &format!(
                "Comma-separated tool IDs: {}. Pool workers can use cargo_test. Empty = no tools",
                crate::tool_catalog::agent_profile_tools()
                    .map(|(_, id, _)| id)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            false,
            FieldKind::Text,
        ),
        field(
            "vision",
            "Image input",
            if a.vision { "enabled" } else { "disabled" },
            if llama_cpp {
                "Requires a vision-capable GGUF. Its matching Hub projector downloads on first use. For a local file, place mmproj-F16.gguf beside the weights."
            } else if cfg!(windows) {
                "Enable only for models that accept images; Alt+V attaches a clipboard image"
            } else {
                "Enable only for models that accept images; Ctrl+V attaches a clipboard image"
            },
            true,
            FieldKind::Choice {
                choices: vec![
                    choice("disabled", "Disabled", "Text only"),
                    choice("enabled", "Enabled", "Model supports vision"),
                ],
            },
        ),
        field(
            "scope",
            "Scope",
            scope.value(),
            "Global agents are available in every project; MCP servers and skills stay per project",
            true,
            FieldKind::Choice {
                choices: vec![
                    choice("global", "Global", "Available in every project"),
                    choice("project", "This project", "Only in this project"),
                ],
            },
        ),
    ]
}

fn generation_fields(
    a: &Agent,
    store: &ProfileStore,
    caps: Option<&crate::providers::uzu::Capabilities>,
) -> Vec<FormField> {
    let mut fields = vec![field(
        "output",
        "Output budget (advanced)",
        a.max_output_tokens
            .map_or_else(String::new, |n| n.to_string()),
        &output_budget_help(a, store),
        false,
        FieldKind::Text,
    )];
    if store.uses_llama_cpp(a)
        || (a.provider.is_empty()
            && store
                .providers()
                .profiles
                .values()
                .any(|provider| provider.kind == ProviderKind::LlamaCpp))
    {
        fields.push(field(
            "thinking_budget", "Reasoning budget (advanced)",
            a.thinking_budget.map_or_else(String::new, |n| n.to_string()),
            "llama.cpp tokens for reasoning within the output budget. Empty uses the server default. 0 disables reasoning on supported templates.",
            false, FieldKind::Text,
        ));
    }
    let levels = model::efforts(
        store
            .provider(&a.provider)
            .map(|p| p.kind)
            .unwrap_or_default(),
    );
    let saved = a.reasoning_effort.as_deref().unwrap_or("default");
    let selected = caps.map_or(saved, |caps| caps.effort_value(saved).unwrap_or("default"));
    fields.push(field(
        "effort",
        "Reasoning effort",
        selected,
        "Default uses the model setting. Also available through /effort",
        true,
        FieldKind::Choice {
            choices: caps.map_or_else(|| effort_choices(levels), super::effort::mirai_choices),
        },
    ));
    fields
}

fn output_budget_help(agent: &Agent, store: &ProfileStore) -> String {
    match store.provider(&agent.provider).map(|provider| provider.kind) {
        Some(ProviderKind::Uzu) => format!(
            "Empty allows up to {} tokens per Uzu generation, including reasoning and tool calls",
            crate::providers::uzu::DEFAULT_OUTPUT_BUDGET
        ),
        Some(ProviderKind::LlamaCpp) => format!(
            "Empty uses the llama.cpp default of {} tokens per generation, including reasoning",
            roomkit_providers_llamacpp::LlamaCppConfig::default().max_tokens
        ),
        _ => "Leave empty to use this connection’s output policy, or enter a fixed limit for reasoning and the answer".into(),
    }
}
