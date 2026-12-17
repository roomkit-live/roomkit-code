//! Speech adapters and their offline catalogs. Connections and credentials belong to /providers.
use super::settings::VoiceAgent;
use crate::profiles::model::{Authentication, Provider};
use crate::providers::ProviderKind;
use roomkit_providers_gemini::live::{GeminiLiveConfig, GeminiLiveProvider};
use roomkit_providers_openai::live::{OpenAILiveProvider, OpenAiLiveConfig};
use roomkit_realtime::RealtimeVoiceProvider;
use roomkit_tui::protocol::Choice;
use std::{collections::BTreeMap, sync::Arc};

pub(super) const DUPLEX: &str = "gemini-live-duplex-1";

pub(super) type Connections = BTreeMap<String, Provider>;

/// The realtime speech protocol selected by a saved provider connection.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Adapter {
    #[default]
    GptLive,
    GeminiLive,
}

impl Adapter {
    pub fn id(self) -> &'static str {
        match self {
            Self::GptLive => "gpt-live",
            Self::GeminiLive => "gemini-live",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GptLive => "GPT-Live",
            Self::GeminiLive => "Gemini Live",
        }
    }

    pub(super) fn for_connection(p: &Provider) -> Result<Self, &'static str> {
        if matches!(p.authentication, Authentication::ChatGpt { .. }) {
            return Err("ChatGPT sign-in is for coding. GPT-Live requires an API key connection.");
        }
        if matches!(p.authentication, Authentication::Google { .. }) {
            return Err(
                "Google sign-in is for coding. Gemini Live requires a Gemini Developer API key.",
            );
        }
        if p.subscription.is_some() {
            return Err(
                "This coding subscription does not provide a realtime voice API connection.",
            );
        }
        let adapter = match p.kind {
            ProviderKind::OpenAi | ProviderKind::OpenAiApi => Self::GptLive,
            ProviderKind::Gemini => Self::GeminiLive,
            _ => return Err("This connection has no supported realtime voice adapter."),
        };
        match p.authentication {
            Authentication::Stored { .. } | Authentication::Environment { .. } => Ok(adapter),
            _ => Err("Choose an API key for this connection in /providers."),
        }
    }

    pub(super) fn input_rate(self) -> u32 {
        match self {
            Self::GptLive => 24_000,
            Self::GeminiLive => 16_000,
        }
    }

    pub fn models(self) -> Vec<Choice> {
        match self {
            Self::GptLive => OpenAILiveProvider::available_models()
                .into_iter()
                .map(|m| Choice::new(m.id.clone(), m.display_name.unwrap_or(m.id)))
                .collect(),
            Self::GeminiLive => vec![
                Choice::new("gemini-4-live", "Gemini 4 Live"),
                Choice::new("gemini-live-1", "Gemini Live 1"),
                Choice::new(DUPLEX, "Gemini Live Duplex 1").with_description(
                    "Talk over replies with native captions. Typed chat joins the next call.",
                ),
            ],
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
            Self::GeminiLive => GEMINI_VOICES
                .iter()
                .map(|(id, tone)| Choice::new(*id, *id).with_description(*tone))
                .collect(),
        }
    }

    pub(super) fn build(
        self,
        saved: &VoiceAgent,
        p: &Provider,
        preview: roomkit_providers_client::realtime::InputPreviewCallback,
    ) -> crate::Result<Arc<dyn RealtimeVoiceProvider>> {
        p.kind.check_endpoint(&p.base_url)?;
        p.check_credential_transport()?;
        let key = p.authentication.key()?;
        if key.trim().is_empty() {
            return Err("Set an API key for the voice connection in /providers".into());
        }
        match self {
            Self::GeminiLive => {
                let mut config = GeminiLiveConfig::new(key);
                config.model.clone_from(&saved.model);
                config.live_captions = saved.live_captions && !config.is_duplex();
                let provider = GeminiLiveProvider::new(config)?;
                provider.on_input_preview(preview);
                Ok(Arc::new(provider))
            }
            Self::GptLive => {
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

// Offline prebuilt voice catalogue shared with RoomKit’s Gemini Live Python adapter.
const GEMINI_VOICES: &[(&str, &str)] = &[
    ("Zephyr", "Bright"),
    ("Puck", "Upbeat"),
    ("Charon", "Informative"),
    ("Kore", "Firm"),
    ("Fenrir", "Excitable"),
    ("Leda", "Youthful"),
    ("Orus", "Firm"),
    ("Aoede", "Breezy"),
    ("Callirrhoe", "Easy-going"),
    ("Autonoe", "Bright"),
    ("Enceladus", "Breathy"),
    ("Iapetus", "Clear"),
    ("Umbriel", "Easy-going"),
    ("Algieba", "Smooth"),
    ("Despina", "Smooth"),
    ("Erinome", "Clear"),
    ("Algenib", "Gravelly"),
    ("Rasalgethi", "Informative"),
    ("Laomedeia", "Upbeat"),
    ("Achernar", "Soft"),
    ("Alnilam", "Firm"),
    ("Schedar", "Even"),
    ("Gacrux", "Mature"),
    ("Pulcherrima", "Forward"),
    ("Achird", "Friendly"),
    ("Zubenelgenubi", "Casual"),
    ("Vindemiatrix", "Gentle"),
    ("Sadachbia", "Lively"),
    ("Sadaltager", "Knowledgeable"),
    ("Sulafat", "Warm"),
];
