//! Machine-wide audio devices and named voice agents. Connection secrets stay in /providers.
use super::provider::Adapter;
use crate::storage::document::Document;
use cpal::traits::{DeviceTrait, HostTrait};
use roomkit_providers_local_audio::{AudioDevice, LocalAudioOptions, WebRtcAecProvider};
use roomkit_tui::protocol::Choice;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, sync::Arc};

mod editor;
pub(super) use editor::Editor;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct VoiceAgent {
    pub name: String,
    pub connection: Option<String>,
    pub model: String,
    pub voice: String,
}
impl Default for VoiceAgent {
    fn default() -> Self {
        Self {
            name: "GPT-Live".into(),
            connection: None,
            model: "gpt-live-1.1".into(),
            voice: "marin".into(),
        }
    }
}
impl VoiceAgent {
    pub fn validate(&self, adapter: Adapter) -> crate::Result<()> {
        if !adapter.models().iter().any(|m| m.value == self.model) {
            return Err("Choose a supported realtime model in /voice settings".into());
        }
        if !adapter.voices().iter().any(|v| v.value == self.voice) {
            return Err("Choose a supported voice in /voice settings".into());
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(try_from = "Stored")]
pub(super) struct Settings {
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
    pub fn load(dir: &Path) -> crate::Result<Document<Self>> {
        Ok(Document::load(dir.join("voice.json"))?)
    }
    pub fn active(&self) -> crate::Result<&VoiceAgent> {
        self.selected
            .as_ref()
            .and_then(|id| self.agents.get(id))
            .ok_or_else(|| "Select a voice agent in /voice settings".into())
    }
    pub fn audio(&self) -> LocalAudioOptions {
        LocalAudioOptions {
            input_device: self.input.clone().map(AudioDevice::Name),
            output_device: self.output.clone().map(AudioDevice::Name),
            aec: Some(Arc::new(WebRtcAecProvider::new(None))),
            input_sample_rate: 24_000,
            mute_mic_during_playback: false,
            ..Default::default()
        }
    }
}

fn devices(list: Result<impl Iterator<Item = cpal::Device>, cpal::DevicesError>) -> Vec<Choice> {
    let mut out = vec![Choice::new("", "System default")];
    for device in list.into_iter().flatten() {
        let Ok(description) = device.description() else {
            continue;
        };
        let name = description.name();
        let id = device
            .id()
            .map_or_else(|_| name.to_owned(), |id| id.to_string());
        if name.is_empty()
            || id.is_empty()
            || id.len() > 1024
            || name.len() > 256
            || name.chars().any(char::is_control)
            || out.iter().any(|c| c.value == id)
        {
            continue;
        }
        out.push(Choice::new(id, name));
        if out.len() == 499 {
            break;
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Device {
    Input,
    Output,
}
impl Device {
    fn label(self) -> &'static str {
        match self {
            Self::Input => "Microphone",
            Self::Output => "Speaker or headphones",
        }
    }
    fn choices(self) -> Vec<Choice> {
        let host = cpal::default_host();
        match self {
            Self::Input => devices(host.input_devices()),
            Self::Output => devices(host.output_devices()),
        }
    }
    fn selected(self, settings: &Settings) -> &Option<String> {
        match self {
            Self::Input => &settings.input,
            Self::Output => &settings.output,
        }
    }
}

#[cfg(test)]
mod tests;
