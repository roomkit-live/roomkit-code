//! Per-machine settings for the next voice session. Keys stay in connection profiles.
use super::provider::{self, Adapter, Connections};
use crate::{profiles::voice_connections, storage::document::Document};
use cpal::traits::{DeviceTrait, HostTrait};
use roomkit_providers_local_audio::{AudioDevice, LocalAudioOptions, WebRtcAecProvider};
use roomkit_tui::protocol::{Choice, FieldKind, FormField, FormSpec, FormValues};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc};

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Preferences {
    pub connection: Option<String>,
    pub model: String,
    pub voice: String,
    pub input: Option<String>,
    pub output: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            connection: None,
            model: "gpt-live-1.1".into(),
            voice: "marin".into(),
            input: None,
            output: None,
        }
    }
}

impl Preferences {
    pub fn load(dir: &Path) -> crate::Result<Document<Self>> {
        Ok(Document::load(dir.join("voice.json"))?)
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

pub(super) struct Editor {
    pub form: FormSpec,
    saved: Document<Preferences>,
}

fn select(name: &str, label: &str, value: &str, mut choices: Vec<Choice>) -> FormField {
    if !choices.iter().any(|c| c.value == value) {
        choices.push(Choice::new(value, "Unavailable (previous selection)"));
    }
    FormField::new(name, label, FieldKind::Choice { choices }).with_value(value)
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

impl Editor {
    pub fn open(dir: &Path) -> crate::Result<Self> {
        let connections = voice_connections(dir)?;
        let host = cpal::default_host();
        Ok(Self::new(
            Preferences::load(dir)?,
            &connections,
            devices(host.input_devices()),
            devices(host.output_devices()),
        ))
    }

    fn new(
        saved: Document<Preferences>,
        connections: &Connections,
        inputs: Vec<Choice>,
        outputs: Vec<Choice>,
    ) -> Self {
        let p = &saved.value;
        let adapter = p
            .connection
            .as_ref()
            .and_then(|id| connections.get(id))
            .and_then(Adapter::for_connection)
            .unwrap_or(Adapter::GptLive);
        let mut providers = vec![Choice::new("", "Automatic (OpenAI API)")];
        providers.extend(
            connections
                .values()
                .filter(|c| Adapter::for_connection(c).is_some())
                .map(|c| Choice::new(&c.id, &c.label)),
        );
        let fields = vec![
            select(
                "connection",
                "Provider connection",
                p.connection.as_deref().unwrap_or(""),
                providers,
            ),
            select("model", "Voice agent model", &p.model, adapter.models()),
            select("voice", "Speaking voice", &p.voice, adapter.voices()),
            select(
                "input",
                "Microphone",
                p.input.as_deref().unwrap_or(""),
                inputs,
            ),
            select(
                "output",
                "Speaker or headphones",
                p.output.as_deref().unwrap_or(""),
                outputs,
            ),
        ];
        let form = FormSpec::new(uuid::Uuid::new_v4().to_string(), "voice", "Voice settings", fields)
            .with_description("Connections come from /providers. Choose a connection that serves realtime voice. Changes apply to your next voice session on this machine.")
            .with_dismiss("dismiss-settings");
        Self { form, saved }
    }

    pub fn save(&mut self, dir: &Path, form: &str, values: &FormValues) -> crate::Result<()> {
        if form != self.form.id {
            return Err("Reopen /voice settings before saving".into());
        }
        let value = |name: &str| -> crate::Result<String> {
            let v = values.get(name).ok_or("Missing voice setting")?;
            let field = self.form.fields.iter().find(|f| f.name == name);
            let Some(FieldKind::Choice { choices }) = field.map(|f| &f.kind) else {
                return Err("Unknown voice setting".into());
            };
            if !choices.iter().any(|choice| choice.value == v) {
                return Err("Unknown voice setting. Reopen /voice settings".into());
            }
            Ok(v.to_owned())
        };
        let some = |v: String| (!v.is_empty()).then_some(v);
        let prefs = Preferences {
            connection: some(value("connection")?),
            model: value("model")?,
            voice: value("voice")?,
            input: some(value("input")?),
            output: some(value("output")?),
        };
        let connections = voice_connections(dir)?;
        prefs.validate(provider::resolve(&prefs, &connections)?.0)?;
        Ok(self.saved.save(prefs)?)
    }
}

#[cfg(test)]
mod tests;
