//! Speech adapters and their offline catalogs. Connections and credentials belong to /providers.
use super::settings::VoiceAgent;
use crate::profiles::model::{Authentication, Provider};
use crate::providers::ProviderKind;
use gpt_live::live::{OpenAILiveProvider, OpenAiLiveConfig};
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

    pub fn for_connection(p: &Provider) -> Option<Self> {
        match (&p.kind, &p.authentication) {
            (
                ProviderKind::OpenAi,
                Authentication::Stored { .. } | Authentication::Environment { .. },
            ) if p.subscription.is_none() => Some(Self::GptLive),
            _ => None,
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
        connection: Option<&Provider>,
    ) -> crate::Result<Arc<dyn RealtimeVoiceProvider>> {
        match self {
            Self::GptLive => {
                let mut config = if let Some(p) = connection {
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
                            return Err(
                                "The voice connection needs an HTTP or HTTPS API base".into()
                            );
                        }
                    };
                    url.set_scheme(scheme)
                        .map_err(|()| "Invalid voice endpoint")?;
                    url.path_segments_mut()
                        .map_err(|()| "Invalid voice API base")?
                        .pop_if_empty()
                        .extend(["live", "sessions"]);
                    config.base_url = url.into();
                    config
                } else {
                    let key = std::env::var("OPENAI_API_KEY")
                        .ok()
                        .filter(|k| !k.trim().is_empty())
                        .ok_or("No OpenAI API key for voice. Add an API connection for https://api.openai.com/v1 in /providers, then choose it in /voice settings.")?;
                    OpenAiLiveConfig::integrator(key)
                };
                config.model.clone_from(&saved.model);
                Ok(Arc::new(OpenAILiveProvider::new(config)?))
            }
        }
    }
}

pub(super) fn resolve<'a>(
    saved: &VoiceAgent,
    connections: &'a Connections,
) -> crate::Result<(Adapter, Option<&'a Provider>)> {
    if let Some(id) = &saved.connection {
        let p = connections.get(id).ok_or(
            "The selected voice connection was removed. Choose another in /voice settings.",
        )?;
        let adapter = Adapter::for_connection(p).ok_or(
            "This connection cannot serve realtime voice. Choose another in /voice settings.",
        )?;
        return Ok((adapter, Some(p)));
    }
    // Only choose an official endpoint automatically. A compatible proxy is an explicit choice.
    let mut official = connections.values().filter(|p| {
        Adapter::for_connection(p).is_some()
            && p.base_url.trim_end_matches('/') == "https://api.openai.com/v1"
    });
    let first = official.next();
    if official.next().is_some() {
        return Err("Choose which OpenAI connection to use in /voice settings".into());
    }
    Ok((Adapter::GptLive, first))
}
