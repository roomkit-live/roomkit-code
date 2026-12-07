//! Persisted voice profiles are shared across projects.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct VoiceAgent {
    pub name: String,
    pub connection: Option<String>,
    pub model: String,
    pub voice: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_captions: bool,
}
impl Default for VoiceAgent {
    fn default() -> Self {
        Self {
            name: "GPT-Live".into(),
            connection: None,
            model: "gpt-live-1.1".into(),
            voice: "marin".into(),
            live_captions: false,
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(try_from = "Stored")]
pub(crate) struct Settings {
    pub selected: Option<String>,
    pub agents: BTreeMap<String, VoiceAgent>,
    pub input: Option<String>,
    pub output: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Stored {
    Named {
        selected: Option<String>,
        agents: BTreeMap<String, VoiceAgent>,
        input: Option<String>,
        output: Option<String>,
    },
    Legacy {
        connection: Option<String>,
        model: Option<String>,
        voice: Option<String>,
        input: Option<String>,
        output: Option<String>,
    },
}

impl TryFrom<Stored> for Settings {
    type Error = &'static str;
    fn try_from(stored: Stored) -> Result<Self, Self::Error> {
        match stored {
            Stored::Named {
                selected,
                agents,
                input,
                output,
            } => {
                if agents.len() > 128
                    || selected.as_ref().is_some_and(|id| !agents.contains_key(id))
                {
                    return Err("Invalid voice agent selection");
                }
                Ok(Self {
                    selected,
                    agents,
                    input,
                    output,
                })
            }
            Stored::Legacy {
                connection,
                model,
                voice,
                input,
                output,
            } => {
                let mut agent = VoiceAgent {
                    connection,
                    ..Default::default()
                };
                if let Some(model) = model {
                    agent.model = model;
                }
                if let Some(voice) = voice {
                    agent.voice = voice;
                }
                Ok(Self {
                    input,
                    output,
                    ..Self::with_agent(agent)
                })
            }
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::with_agent(VoiceAgent::default())
    }
}

impl Settings {
    fn with_agent(agent: VoiceAgent) -> Self {
        Self {
            selected: Some("default".into()),
            agents: BTreeMap::from([("default".into(), agent)]),
            input: None,
            output: None,
        }
    }
}
