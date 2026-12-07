//! The menus of `/providers`, `/agents` and `/effort`: what each entry
//! offers.
use super::*;

pub(super) fn effort_choices(levels: &[&str]) -> Vec<Choice> {
    std::iter::once(choice(
        "default",
        "Provider default",
        "Let the model use its default effort",
    ))
    .chain(
        levels
            .iter()
            .map(|e| choice(*e, *e, "Choose a level supported by this model")),
    )
    .collect()
}

/// What a connection's entry in `/providers` offers.
pub(super) fn provider_menu(
    current: &SessionConfig,
    id: &str,
    provider: &Provider,
) -> CommandResult {
    let entries = if let Some((service, account)) = provider.authentication.account() {
        vec![
            choice(
                service.action(crate::accounts::Action::Account(account)),
                format!("Manage {} account", service.name()),
                "Choose models, sign in or sign out",
            ),
            choice(
                Action::Delete {
                    command: "providers",
                    id,
                }
                .to_string(),
                "Delete provider",
                "Remove this connection; account sign-out is separate",
            ),
        ]
    } else {
        vec![
            choice(
                Action::EditProvider(id).to_string(),
                "Edit connection",
                if provider.kind.is_local() {
                    "Local model connection"
                } else if provider.subscription().is_some() {
                    "Name, API key and timeout"
                } else {
                    "URL, authentication and timeout"
                },
            ),
            choice(
                Action::TestProvider(id).to_string(),
                if provider.kind.is_local() {
                    "Choose a local model"
                } else {
                    "Test connection and list models"
                },
                if provider.kind == ProviderKind::LlamaCpp {
                    "Browse cached GGUF files or search Hugging Face"
                } else if provider.kind == ProviderKind::Uzu {
                    "Choose an installed Mirai model or open the catalogue"
                } else {
                    "Read-only GET /models; no conversation is sent"
                },
            ),
            choice(
                Action::Delete {
                    command: "providers",
                    id,
                }
                .to_string(),
                "Delete provider",
                "Remove this shared connection if no agents use it",
            ),
        ]
    };
    choices(current, "providers", &provider.label, entries)
}

/// What an agent's entry in `/agents` offers.
pub(super) fn agent_menu(
    current: &SessionConfig,
    id: &str,
    agent: &Agent,
    connection: &str,
) -> CommandResult {
    let entries = vec![
        choice(
            Action::SelectAgent(id).to_string(),
            "Select agent",
            format!("{connection} · {}", agent.model),
        ),
        choice(
            Action::AgentModels(id).to_string(),
            "Change model",
            "Choose among the models its connection serves",
        ),
        choice(
            Action::EditAgent(id).to_string(),
            "Edit agent",
            "Provider, model, effort, instructions and tools",
        ),
        choice(
            Action::Delete {
                command: "agents",
                id,
            }
            .to_string(),
            "Delete agent",
            "Remove this profile; keep conversation history",
        ),
    ];
    choices(current, "agents", &agent.label, entries)
}

// Compatible servers can have any name and speak the same protocol as a branded API.
fn provider_brand(provider: &Provider) -> Option<&'static str> {
    if let Some(subscription) = provider.subscription() {
        return Some(subscription.id);
    }
    if matches!(provider.authentication, Authentication::Google { .. }) {
        return Some("gemini");
    }
    match provider.kind {
        ProviderKind::Uzu => Some("uzu"),
        ProviderKind::LlamaCpp => Some("llamacpp"),
        _ => match url::Url::parse(&provider.base_url).ok()?.host_str()? {
            "api.openai.com" => Some("openai"),
            "api.anthropic.com" => Some("anthropic"),
            "generativelanguage.googleapis.com" => Some("gemini"),
            "openrouter.ai" => Some("openrouter"),
            _ => None,
        },
    }
}

fn uzu_choice() -> Choice {
    let (label, description) = match crate::providers::uzu::check_platform() {
        Ok(()) if cfg!(target_os = "linux") => (
            "Set up Uzu",
            "Run Mirai models on this device · experimental on Linux, needs Vulkan 1.3",
        ),
        Ok(()) => ("Set up Uzu", "Run Mirai models on this device"),
        Err(_) => (
            "Uzu requirements",
            "See why Uzu is unavailable with this build or operating system",
        ),
    };
    choice(
        Action::AddLocal(ProviderKind::Uzu).to_string(),
        label,
        description,
    )
    .with_provider_brand("uzu")
}

pub(in crate::profiles) fn provider_choices(
    store: &ProfileStore,
    current: &SessionConfig,
) -> CommandResult {
    let mut entries = vec![
        uzu_choice(),
        choice(
            Action::AddLocal(ProviderKind::LlamaCpp).to_string(),
            "Set up llama.cpp",
            "Run GGUF models on this device",
        )
        .with_provider_brand("llamacpp"),
        choice(
            Action::Hardware.to_string(),
            "Device hardware",
            hardware::device().summary(),
        ),
        choice(
            Action::AddOpenAi.to_string(),
            "+ Add OpenAI API",
            "Connect directly to OpenAI with your API key",
        )
        .with_provider_brand("openai"),
    ];
    entries.extend(super::subscriptions::ALL.iter().map(|subscription| {
        let offer = &subscription.offer;
        choice(offer.action, offer.label, offer.description).with_provider_brand(subscription.id)
    }));
    entries.push(
        choice(
            crate::accounts::Service::Google.action(crate::accounts::Action::Menu),
            "Sign in with Google",
            "Use Gemini with a Google account and a Cloud quota project",
        )
        .with_provider_brand("google"),
    );
    entries.push(choice(
        Action::AddApi.to_string(),
        "Other API or server",
        "Connect Anthropic, Gemini, OpenRouter or a server with an OpenAI-compatible endpoint",
    ));
    entries.extend(store.providers().profiles.values().map(|p| {
        let mut entry = choice(
            Action::OpenProvider {
                id: &p.id,
                edit: false,
            }
            .to_string(),
            &p.label,
            p.kind.info().label,
        );
        let kind = p
            .subscription()
            .map_or(p.kind.info().label, |service| service.name);
        let authentication = match p.authentication {
            Authentication::None => "No credentials",
            Authentication::Stored { .. } => "Saved API key",
            Authentication::Environment { .. } => "Environment variable",
            Authentication::ChatGpt { .. } => "ChatGPT account",
            Authentication::Google { .. } => "Google account",
        };
        entry = entry.with_setting(
            if p.kind.is_local() {
                "Local connections"
            } else {
                "API and account connections"
            },
            roomkit_tui::protocol::SettingRole::Row,
            "",
        );
        entry.provider_brand = provider_brand(p).map(str::to_owned);
        entry.provider_profile = Some(Box::new(roomkit_tui::protocol::ProviderProfileSummary {
            kind: kind.into(),
            endpoint: if p.kind.is_local() {
                "On this device"
            } else {
                &p.base_url
            }
            .into(),
            authentication: authentication.into(),
        }));
        entry
    }));
    choices(
        current,
        "providers",
        "Providers · shared across your projects",
        entries,
    )
}
pub(super) fn agent_choices(store: &ProfileStore, current: &SessionConfig) -> CommandResult {
    let mut entries = vec![choice(
        "new",
        "+ Add agent",
        "Choose its connection and model, then its instructions and tools",
    )];
    for (agent, scope) in store.agents() {
        let connection = store.provider(&agent.provider);
        let connection_name = connection.map_or("Unavailable connection", |p| p.label.as_str());
        let settings = format!("{} · {connection_name} · {}", scope.value(), agent.model);
        let detail = if agent.description.is_empty() {
            settings
        } else {
            format!(
                "{} · {settings}",
                agent.description.lines().collect::<Vec<_>>().join(" ")
            )
        };
        let mut entry = choice(
            Action::OpenAgent(&agent.id).to_string(),
            format!(
                "{}{}",
                if current.agent.as_str() == agent.id {
                    "● "
                } else {
                    ""
                },
                agent.label
            ),
            detail,
        );
        let model = connection
            .filter(|p| p.kind == ProviderKind::LlamaCpp)
            .and_then(|_| crate::local_models::display_name(&agent.model))
            .unwrap_or(agent.model);
        entry.agent_profile = Some(Box::new(roomkit_tui::protocol::AgentProfileSummary {
            group: match scope {
                Scope::Global => "Global agents",
                Scope::Project => "Project agents",
            }
            .into(),
            purpose: agent.description,
            connection: connection_name.into(),
            model,
        }));
        entries.push(entry);
    }
    choices(
        current,
        "agents",
        "Agents · global and project profiles",
        entries,
    )
}
