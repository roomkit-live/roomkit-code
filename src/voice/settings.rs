//! Machine-wide audio devices and named voice agents. Connection secrets stay in /providers.
use super::provider::Adapter;
pub(super) use crate::profiles::voice::{Settings, VoiceAgent};
use crate::storage::document::Document;
use cpal::traits::{DeviceTrait, HostTrait};
use roomkit_providers_local_audio::{AudioDevice, LocalAudioOptions, WebRtcAecProvider};
use roomkit_tui::protocol::Choice;
use std::{path::Path, sync::Arc};

mod editor;
pub(super) use editor::Editor;

impl VoiceAgent {
    fn select_model(&mut self, model: String) {
        if model == super::provider::DUPLEX {
            self.live_captions = false;
        }
        self.model = model;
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

impl Settings {
    pub fn load(dir: &Path) -> crate::Result<Document<Self>> {
        Ok(Document::load(dir.join("voice.json"))?)
    }
    pub fn active(&self) -> crate::Result<&VoiceAgent> {
        self.selected
            .as_ref()
            .and_then(|id| self.agents.get(id))
            .ok_or_else(|| "Select a voice agent in /voice settings".into())
    }
    pub fn audio(&self, adapter: Adapter) -> LocalAudioOptions {
        LocalAudioOptions {
            input_device: self.input.clone().map(AudioDevice::Name),
            output_device: self.output.clone().map(AudioDevice::Name),
            aec: Some(Arc::new(WebRtcAecProvider::new(None))),
            input_sample_rate: adapter.input_rate(),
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
