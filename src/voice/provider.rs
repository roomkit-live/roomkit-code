//! Speech adapters and their offline catalogs. Connections and credentials belong to /providers.
use super::settings::VoiceAgent;
use crate::profiles::model::{Authentication, Provider};
use crate::providers::ProviderKind;
use roomkit_providers_openai::live::{OpenAILiveProvider, OpenAiLiveConfig};
use roomkit_realtime::RealtimeVoiceProvider;
use roomkit_tui::protocol::Choice;
use std::{collections::BTreeMap, sync::Arc};

pub(super) type Connections = BTreeMap<String, Provider>;

/// The speech protocol a connection can serve. Text-only and subscription connections
/// cannot open an integrator-delegated realtime session.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Adapter {
    #[default]
    GptLive,
}

impl Adapter {
    pub fn id(self) -> &'static str {
        match self {
            Self::GptLive => "gpt-live",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GptLive => "GPT-Live",
        }
    }

    pub(super) fn for_connection(p: &Provider) -> Result<Self, &'static str> {
        if matches!(p.authentication, Authentication::ChatGpt { .. }) {
            return Err("ChatGPT sign-in is for coding. GPT-Live requires an API key connection.");
        }
        if p.subscription.is_some() {
            return Err("This coding subscription does not provide a GPT-Live API connection.");
        }
        if !matches!(p.kind, ProviderKind::OpenAi | ProviderKind::OpenAiApi) {
            return Err("This connection has no supported realtime voice adapter.");
        }
        match p.authentication {
            Authentication::Stored { .. } | Authentication::Environment { .. } => Ok(Self::GptLive),
            _ => Err("GPT-Live requires API key authentication on this connection."),
        }
    }

    pub fn models(self) -> Vec<Choice> {
        match self {
            Self::GptLive => OpenAILiveProvider::available_models()
                .into_iter()
                .map(|m| Choice::new(m.id.clone(), m.display_name.unwrap_or(m.id)))
                .collect(),
        }
    }

    pub fn voices(self) -> Vec<Choice> {
        match self {
            Self::GptLive => OpenAILiveProvider::available_voices()
                .into_iter()
                .map(|v| {
                    let label = v.name.as_deref().unwrap_or(&v.id);
                    let label = v
                        .language
                        .map_or_else(|| label.to_owned(), |lang| format!("{label} ({lang})"));
                    Choice::new(v.id, label)
                })
                .collect(),
        }
    }

    pub(super) fn build(
        self,
        saved: &VoiceAgent,
        p: &Provider,
    ) -> crate::Result<Arc<dyn RealtimeVoiceProvider>> {
        match self {
            Self::GptLive => {
                p.check_credential_transport()?;
                let key = p.authentication.key()?;
                if key.trim().is_empty() {
                    return Err("Set an API key for the voice connection in /providers".into());
                }
                let mut config = OpenAiLiveConfig::integrator(key);
                // Keep custom endpoints and credentials on their original host and API base.
                let mut url = url::Url::parse(&p.base_url)?;
                let scheme = match url.scheme() {
                    "https" => "wss",
                    "http" => "ws",
                    _ => {
                        return Err("The voice connection needs an HTTP or HTTPS API base".into());
                    }
                };
                url.set_scheme(scheme)
                    .map_err(|()| "Invalid voice endpoint")?;
                url.path_segments_mut()
                    .map_err(|()| "Invalid voice API base")?
                    .pop_if_empty()
                    .extend(["live", "sessions"]);
                config.base_url = url.into();
                config.model.clone_from(&saved.model);
                Ok(Arc::new(OpenAILiveProvider::new(config)?))
            }
        }
    }
}

pub(super) fn resolve<'a>(
    saved: &VoiceAgent,
    connections: &'a Connections,
) -> crate::Result<(Adapter, &'a Provider)> {
    let id = saved
        .connection
        .as_ref()
        .ok_or("Choose a saved provider connection in /voice settings → Provider connection.")?;
    let profile = connections
        .get(id)
        .ok_or("The selected voice connection was removed. Choose another in /voice settings.")?;
    Ok((Adapter::for_connection(profile)?, profile))
}
