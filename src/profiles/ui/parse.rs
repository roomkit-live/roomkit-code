//! Reading a submitted connection or agent form into the profile it
//! describes.
use super::*;

pub(super) fn managed_account(service: crate::accounts::Service) -> String {
    format!(
        "Manage {name} connections through the {name} account menu",
        name = service.name()
    )
}
pub(in crate::profiles) fn value<'a>(values: &'a FormValues, key: &str) -> &'a str {
    values.get(key).unwrap_or("")
}
pub(super) fn identity(id: &str, original: Option<&str>, exists: bool) -> Result<(), String> {
    if original.is_some_and(|old| old != id) {
        return Err("Existing profile IDs cannot be renamed".into());
    }
    if original.is_none() && exists {
        return Err("This profile ID already exists".into());
    }
    Ok(())
}
#[derive(Clone)]
pub(super) enum ConnectionForm {
    General(Option<String>),
    NewLocal(ProviderKind),
    Subscription {
        subscription: &'static subscriptions::Subscription,
        original: Option<String>,
    },
}

impl ConnectionForm {
    /// Read the saved connection and whether to offer the new connection's models.
    pub(super) fn parse(
        &self,
        values: &FormValues,
        state: &State,
    ) -> Result<(Provider, bool), String> {
        match self {
            Self::NewLocal(kind) => {
                let profile = Provider {
                    id: uuid::Uuid::new_v4().to_string(),
                    kind: *kind,
                    label: value(values, "label").trim().into(),
                    base_url: String::new(),
                    authentication: Authentication::None,
                    subscription: None,
                    llama_binary: crate::local_models::connection_binary(value(
                        values,
                        "llama_binary",
                    ))?,
                    timeout_seconds: 600,
                };
                Ok((profile, true))
            }
            Self::General(original) => Ok((
                parse_provider(values, original.as_deref(), &state.store)?,
                original.is_none(),
            )),
            Self::Subscription {
                subscription,
                original,
            } => Ok((
                subscription_form::parse(values, subscription, original.as_deref(), state)?,
                original.is_none(),
            )),
        }
    }
}

pub(super) fn parse_provider(
    values: &FormValues,
    original: Option<&str>,
    store: &ProfileStore,
) -> Result<Provider, String> {
    let id = value(values, "id").trim();
    identity(id, original, store.providers().profiles.contains_key(id))?;
    if let Some(existing) = original.and_then(|id| store.provider(id)) {
        if let Some((service, _)) = existing.authentication.account() {
            return Err(managed_account(service));
        }
        if let Some(subscription) = existing.subscription() {
            return Err(format!(
                "Edit {} connections from their own form in /providers",
                subscription.name
            ));
        }
    }
    let authentication = match value(values, "auth") {
        "none" => Authentication::None,
        "environment" => Authentication::Environment {
            variable: value(values, "variable").trim().into(),
        },
        "stored" => {
            // A key copied from a console may come with a line break.
            let entered = value(values, "key").trim();
            let key = if entered.is_empty() {
                original
                    .and_then(|id| store.provider(id))
                    .and_then(|p| match &p.authentication {
                        Authentication::Stored { key } => Some(key.clone()),
                        _ => None,
                    })
                    .unwrap_or_default()
            } else {
                entered.into()
            };
            Authentication::Stored { key }
        }
        _ => return Err("Unknown authentication mode".into()),
    };
    let kind = match value(values, "kind") {
        "" => original
            .and_then(|id| store.provider(id))
            .map_or(ProviderKind::OpenAi, |p| p.kind),
        name => <ProviderKind as clap::ValueEnum>::from_str(name, false)
            .map_err(|_| "Choose a provider type from the list")?,
    };
    let url = value(values, "url").trim().trim_end_matches('/');
    let provider = Provider {
        subscription: None,
        kind,
        id: id.into(),
        label: value(values, "label").trim().into(),
        base_url: if url.is_empty() {
            kind.info().default_url
        } else {
            url
        }
        .into(),
        authentication,
        llama_binary: if kind == ProviderKind::LlamaCpp {
            crate::local_models::connection_binary(value(values, "llama_binary"))?
        } else {
            None
        },
        timeout_seconds: value(values, "timeout")
            .trim()
            .parse()
            .map_err(|_| "Timeout must be an integer")?,
    };
    provider.validate()?;
    Ok(provider)
}
pub(super) fn parse_agent(
    values: &FormValues,
    original: Option<&str>,
    gguf: Option<&str>,
    store: &ProfileStore,
) -> Result<(Agent, Scope), String> {
    let id = value(values, "id").trim();
    identity(id, original, store.scope(id).is_some())?;
    let scope = match value(values, "scope") {
        "global" => Scope::Global,
        "project" => Scope::Project,
        _ => return Err("Choose a global or project scope".into()),
    };
    if scope == Scope::Global && store.scope(id) != Some(Scope::Global) {
        store.check_global_id(id)?;
    }
    let capacity = value(values, "context").trim();
    let output = value(values, "output").trim();
    let mut profile =
        Agent {
            global: scope == Scope::Global,
            id: id.into(),
            label: value(values, "label").trim().into(),
            provider: value(values, "provider").into(),
            model: value(values, "model").trim().into(),
            vision: match value(values, "vision") {
                "" | "disabled" => false,
                "enabled" => true,
                _ => return Err("Choose enabled or disabled for image input".into()),
            },
            reasoning_effort: match value(values, "effort") {
                "" | "default" => None,
                effort => Some(effort.into()),
            },
            context_window: super::local_context::capacity(capacity)?,
            max_output_tokens: if output.is_empty() {
                None
            } else {
                Some(output.parse().map_err(
                    |_| "Max output tokens must be a positive number of tokens, or empty",
                )?)
            },
            thinking_budget: local_thinking_budget(store, values)?,
            llama_generation: original
                .and_then(|id| store.agent(id))
                .map(|a| a.llama_generation)
                .unwrap_or_default(),
            description: value(values, "description").trim().replace("\r\n", "\n"),
            delegate_when: value(values, "delegate_when").trim().replace("\r\n", "\n"),
            instructions: value(values, "instructions").into(),
            mcp: original
                .and_then(|id| store.agent(id))
                .map(|agent| agent.mcp.clone())
                .unwrap_or_default(),
            skills: original
                .and_then(|id| store.agent(id))
                .map(|agent| agent.skills.clone())
                .unwrap_or_default(),
            tools: value(values, "tools")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
        };
    if let Some(model) = gguf.filter(|_| store.uses_llama_cpp(&profile)) {
        generation::apply(&mut profile, model, values)?;
    }
    profile.validate()?;
    Ok((profile, scope))
}

fn local_thinking_budget(store: &ProfileStore, values: &FormValues) -> Result<Option<u32>, String> {
    let input = value(values, "thinking_budget").trim();
    let provider = store.provider(value(values, "provider"));
    if input.is_empty() || !provider.is_some_and(|p| p.kind == ProviderKind::LlamaCpp) {
        return Ok(None);
    }
    input
        .parse()
        .map(Some)
        .map_err(|_| "Reasoning budget must be a nonnegative token count or empty".into())
}
