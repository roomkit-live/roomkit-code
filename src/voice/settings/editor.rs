//! The same choice lists and named profiles as /agents. A draft is private to one editor.
use super::{Device, Settings, VoiceAgent};
use crate::{
    profiles::{profile_edit_lease, voice_connections},
    storage::document::Document,
    voice::provider::{self, Adapter, Connections},
};
use roomkit_tui::protocol::{
    Choice, Event, FieldKind, FormField, FormSpec, FormValues, SettingRole,
};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) struct Editor {
    saved: Document<Settings>,
    room: String,
    directory: PathBuf,
    menu: String,
    actions: Vec<Action>,
    draft: Option<(String, VoiceAgent)>,
    form: Option<String>,
}

#[derive(Clone)]
enum Action {
    Home,
    BackToAgent,
    BackToAgents,
    Agents,
    Open(String),
    New,
    Select,
    Name,
    Connections,
    Models,
    Voices,
    Connection(String),
    ActiveConnection,
    SetCaptions(bool),
    ActiveCatalog(Catalog),
    Unavailable(&'static str),
    Model(String),
    ModelThenVoice(String),
    Voice(String),
    Devices(Device),
    Device(Device, Option<String>),
    AddConnection,
    Delete,
    ConfirmDelete,
}

#[derive(Clone, Copy)]
enum Catalog {
    Model,
    ModelThenVoice,
    Voice,
}

type Row = (Action, String, String);

fn row(action: Action, label: impl Into<String>, description: impl Into<String>) -> Row {
    (action, label.into(), description.into())
}

fn marked(selected: bool, label: &str) -> String {
    if selected {
        format!("● {label}")
    } else {
        label.to_owned()
    }
}

impl Action {
    fn presentation(&self) -> (&'static str, SettingRole) {
        use SettingRole::{Back, Destructive, Row, Toolbar};
        match self {
            Self::Home | Self::BackToAgents | Self::BackToAgent => ("", Back),
            Self::New | Self::AddConnection => ("", Toolbar),
            Self::Delete | Self::ConfirmDelete => ("Remove profile", Destructive),
            Self::Devices(_) => ("Audio devices", Row),
            Self::Device(_, _) => ("Available devices", Row),
            Self::ActiveConnection
            | Self::ActiveCatalog(_)
            | Self::SetCaptions(_)
            | Self::Agents => ("Voice profile", Row),
            Self::Open(_) | Self::Select | Self::Name => ("Profile", Row),
            Self::Unavailable(_) => ("Unavailable connections", Row),
            Self::Connection(_) => ("Saved connections", Row),
            Self::Connections | Self::Models | Self::Voices => ("Speech settings", Row),
            Self::Model(_) | Self::ModelThenVoice(_) => ("Realtime models", Row),
            Self::Voice(_) => ("Speaking voices", Row),
        }
    }
}

impl Editor {
    pub fn open(dir: &Path, room: &str) -> crate::Result<Self> {
        Ok(Self {
            saved: Settings::load(dir)?,
            room: room.into(),
            directory: dir.into(),
            menu: String::new(),
            actions: Vec::new(),
            draft: None,
            form: None,
        })
    }

    fn list(&mut self, title: impl Into<String>, rows: Vec<Row>) -> Event {
        self.menu = format!("settings:{}", Uuid::new_v4());
        self.form = None;
        let (actions, choices) = rows
            .into_iter()
            .enumerate()
            .map(|(i, (action, label, description))| {
                let (group, role) = action.presentation();
                let status = if label.starts_with("● ") {
                    "Selected"
                } else {
                    ""
                };
                let choice =
                    Choice::new(format!("{}:{i}", self.menu), label).with_description(description);
                let choice = match action {
                    Action::SetCaptions(enable) => choice.with_setting_switch(group, !enable),
                    _ => choice.with_setting(group, role, status),
                };
                (action, choice)
            })
            .unzip();
        self.actions = actions;
        Event::Choices {
            conversation: self.room.as_str().into(),
            command: "voice".into(),
            title: title.into(),
            choices,
        }
    }

    pub fn home(&mut self) -> Event {
        self.draft = None;
        let s = &self.saved.value;
        let agent = s.active().map_or_else(
            |_| "Choose or add an agent".into(),
            |a| format!("{} · {} · {}", a.name, a.model, a.voice),
        );
        let active = s.active().ok();
        let mut rows = vec![
            row(Action::Agents, "Voice agents", agent),
            row(
                Action::ActiveConnection,
                "Provider connection",
                self.connection_label(active),
            ),
        ];
        if let Some(agent) = active
            && agent.connection.is_some()
        {
            rows.push(row(
                Action::ActiveCatalog(Catalog::Model),
                "Realtime model",
                &agent.model,
            ));
            rows.push(row(
                Action::ActiveCatalog(Catalog::Voice),
                "Speaking voice",
                &agent.voice,
            ));
        }
        if let Some(row) = active.and_then(|agent| self.captions_row(agent)) {
            rows.push(row);
        }
        for device in [Device::Input, Device::Output] {
            let current = device.selected(s).as_ref().map_or_else(
                || "System default".to_owned(),
                |id| {
                    device
                        .choices()
                        .into_iter()
                        .find(|c| &c.value == id)
                        .map_or_else(
                            || "Previously selected device unavailable".into(),
                            |c| c.label,
                        )
                },
            );
            rows.push(row(Action::Devices(device), device.label(), current));
        }
        self.list("Voice settings · Voice agents and audio devices", rows)
    }

    fn captions_row(&self, agent: &VoiceAgent) -> Option<Row> {
        let connections = voice_connections(&self.directory).ok()?;
        let (adapter, _) = provider::resolve(agent, &connections).ok()?;
        (adapter == Adapter::GeminiLive && agent.model != provider::DUPLEX).then(|| {
            let state = if agent.live_captions { "On" } else { "Off" };
            row(
                Action::SetCaptions(!agent.live_captions),
                "Live microphone captions",
                format!("{state} · Preview words as you speak. Starting with your next call, Gemini Transcribe receives microphone audio in a separately billed session when enabled."),
            )
        })
    }

    fn set_captions(&mut self, dir: &Path, enable: bool) -> crate::Result<Event> {
        let active = self.draft.is_none();
        if active {
            self.edit_active()?;
        }
        let (id, agent) = self.draft.as_mut().ok_or("Reopen the voice agent")?;
        let (adapter, _) = provider::resolve(agent, &voice_connections(dir)?)?;
        if adapter != Adapter::GeminiLive || agent.model == provider::DUPLEX {
            return Err("Choose a Gemini Live model with optional captions".into());
        }
        let id = id.clone();
        agent.live_captions = enable;
        self.persist_agent(dir)?;
        if active {
            Ok(self.home())
        } else {
            self.agent_menu(id)
        }
    }

    fn connection_label(&self, agent: Option<&VoiceAgent>) -> String {
        let Some(id) = agent.and_then(|a| a.connection.as_ref()) else {
            return "Choose a saved connection".into();
        };
        voice_connections(&self.directory)
            .ok()
            .and_then(|all| all.get(id).map(|p| p.label.clone()))
            .unwrap_or_else(|| "Saved connection unavailable".into())
    }

    fn agents(&mut self) -> Event {
        self.draft = None;
        let s = &self.saved.value;
        let mut rows = vec![row(
            Action::New,
            "+ Add voice agent",
            "Choose its provider connection, model and speaking voice",
        )];
        rows.extend(s.agents.iter().map(|(id, a)| {
            row(
                Action::Open(id.clone()),
                marked(s.selected.as_ref() == Some(id), &a.name),
                format!("{} · {}", a.model, a.voice),
            )
        }));
        rows.push(row(Action::Home, "Back", "Voice settings"));
        self.list("Voice agents · shared across your projects", rows)
    }

    fn editing(&self) -> crate::Result<&VoiceAgent> {
        Ok(&self.draft.as_ref().ok_or("Reopen the voice agent")?.1)
    }

    fn edit(&mut self) -> crate::Result<&mut VoiceAgent> {
        Ok(&mut self.draft.as_mut().ok_or("Reopen the voice agent")?.1)
    }

    fn agent_menu(&mut self, id: String) -> crate::Result<Event> {
        let agent = self
            .saved
            .value
            .agents
            .get(&id)
            .ok_or("Unknown voice agent")?
            .clone();
        let mut rows = vec![
            row(
                Action::Select,
                "Select agent",
                format!("{} · {}", agent.model, agent.voice),
            ),
            row(
                Action::Connections,
                "Change connection",
                self.connection_label(Some(&agent)),
            ),
            row(Action::Models, "Change model", &agent.model),
            row(Action::Voices, "Change speaking voice", &agent.voice),
            row(Action::Name, "Rename agent", &agent.name),
            row(Action::Delete, "Delete agent", "Remove this voice profile"),
            row(Action::BackToAgents, "Back", "Voice agents"),
        ];
        if let Some(row) = self.captions_row(&agent) {
            rows.insert(4, row);
        }
        let title = agent.name.clone();
        self.draft = Some((id, agent));
        Ok(self.list(title, rows))
    }

    fn connections(&mut self, profiles: &Connections, title: &str) -> crate::Result<Event> {
        let selected = self.editing()?.connection.as_deref();
        let mut rows = Vec::new();
        let mut unavailable = Vec::new();
        for p in profiles.values() {
            match Adapter::for_connection(p) {
                Ok(adapter) => rows.push(row(
                    Action::Connection(p.id.clone()),
                    marked(selected == Some(&p.id), &p.label),
                    format!("{} · {}", adapter.label(), p.base_url),
                )),
                Err(reason) => unavailable.push(row(
                    Action::Unavailable(reason),
                    format!("Unavailable · {}", p.label),
                    reason,
                )),
            }
        }
        rows.push(row(
            Action::AddConnection,
            "+ Add API connection",
            "Save a shared OpenAI or Gemini API key connection",
        ));
        rows.extend(unavailable);
        rows.push(row(Action::Home, "Back", "Voice settings"));
        Ok(self.list(title, rows))
    }

    pub fn menu_id(&self) -> &str {
        &self.menu
    }

    fn pick_connection(&mut self, dir: &Path) -> crate::Result<Event> {
        self.connections(
            &voice_connections(dir)?,
            "Voice agent · choose a saved connection",
        )
    }

    fn edit_active(&mut self) -> crate::Result<()> {
        let id = self
            .saved
            .value
            .selected
            .clone()
            .ok_or("Choose a voice agent first")?;
        self.draft = Some((id, self.saved.value.active()?.clone()));
        Ok(())
    }

    fn active_connections(&mut self, dir: &Path) -> crate::Result<Event> {
        if self.saved.value.selected.is_none() {
            return Ok(self.agents());
        }
        self.edit_active()?;
        self.pick_connection(dir)
    }

    fn use_connection(&mut self, dir: &Path, id: &str) -> crate::Result<Event> {
        let profiles = voice_connections(dir)?;
        let profile = profiles
            .get(id)
            .ok_or("Connection removed. Reopen /voice settings.")?;
        let adapter = Adapter::for_connection(profile)?;
        let (agent_id, agent) = self.draft.as_mut().ok_or("Reopen the voice agent")?;
        let previous = agent
            .connection
            .as_ref()
            .and_then(|key| profiles.get(key))
            .and_then(|saved| Adapter::for_connection(saved).ok())
            .unwrap_or_default();
        if agent.name == previous.label() {
            agent.name = adapter.label().into();
        }
        if agent.connection.as_deref() != Some(id) {
            agent.live_captions = false;
        }
        agent.connection = Some(id.to_owned());
        if self.saved.value.agents.contains_key(agent_id) && agent.validate(adapter).is_ok() {
            let mut view = self.save_agent(dir)?;
            if let Event::Choices { title, .. } = &mut view {
                *title = format!("Voice connection selected · {}", profile.label);
            }
            return Ok(view);
        }
        self.catalog(&profiles, Catalog::ModelThenVoice)
    }

    fn catalog(&mut self, profiles: &Connections, step: Catalog) -> crate::Result<Event> {
        let agent = self.editing()?;
        let (adapter, _) = provider::resolve(agent, profiles)?;
        let (choices, selected, title) = match step {
            Catalog::Model | Catalog::ModelThenVoice => (
                adapter.models(),
                &agent.model,
                "Voice agent · choose a model",
            ),
            Catalog::Voice => (
                adapter.voices(),
                &agent.voice,
                "Voice agent · choose a speaking voice",
            ),
        };
        let mut rows: Vec<_> = choices
            .into_iter()
            .map(|c| {
                let label = marked(c.value == *selected, &c.label);
                let action = match step {
                    Catalog::Model => Action::Model(c.value),
                    Catalog::ModelThenVoice => Action::ModelThenVoice(c.value),
                    Catalog::Voice => Action::Voice(c.value),
                };
                row(action, label, c.description)
            })
            .collect();
        rows.push(row(Action::BackToAgent, "Back", "Voice profile"));
        Ok(self.list(title, rows))
    }

    fn devices(&mut self, device: Device) -> Event {
        let chosen = device.selected(&self.saved.value).as_deref().unwrap_or("");
        let available = device.choices();
        let missing = !available.iter().any(|c| c.value == chosen);
        let mut rows: Vec<_> = available
            .into_iter()
            .map(|c| {
                let label = marked(c.value == chosen, &c.label);
                row(
                    Action::Device(device, (!c.value.is_empty()).then_some(c.value)),
                    label,
                    "",
                )
            })
            .collect();
        rows.push(row(Action::Home, "Back", "Voice settings"));
        let title = if missing {
            format!("{} · previous selection unavailable", device.label())
        } else {
            device.label().into()
        };
        self.list(title, rows)
    }

    fn name(&mut self) -> crate::Result<Event> {
        let agent = self.editing()?;
        let id = Uuid::new_v4().to_string();
        let field = FormField::new("name", "Name", FieldKind::Text)
            .required()
            .with_value(&agent.name);
        let form = FormSpec::new(&id, "voice", "Voice agent profile", vec![field])
            .with_description(format!(
                "{} · {} · {}",
                self.connection_label(Some(agent)),
                agent.model,
                agent.voice
            ))
            .with_dismiss("dismiss-settings");
        self.form = Some(id);
        self.actions.clear();
        Ok(Event::Form {
            conversation: self.room.as_str().into(),
            form,
        })
    }

    pub fn submit(&mut self, dir: &Path, form: &str, values: &FormValues) -> crate::Result<Event> {
        if self.form.as_deref() != Some(form) {
            return Err("Reopen the voice agent before saving".into());
        }
        let name = values.get("name").unwrap_or("").trim();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err("Enter a voice agent name (1–128 bytes)".into());
        }
        self.edit()?.name = name.into();
        self.save_agent(dir)
    }

    fn save_agent(&mut self, dir: &Path) -> crate::Result<Event> {
        self.persist_agent(dir)?;
        Ok(self.agents())
    }

    fn persist_agent(&mut self, dir: &Path) -> crate::Result<()> {
        let _lease = profile_edit_lease(self.saved.path())?;
        let (id, agent) = self.draft.as_ref().ok_or("Reopen the voice agent")?;
        let (adapter, _) = provider::resolve(agent, &voice_connections(dir)?)?;
        agent.validate(adapter)?;
        let mut next = self.saved.value.clone();
        if next.agents.insert(id.clone(), agent.clone()).is_none() {
            next.selected = Some(id.clone());
        }
        self.saved.save(next)?;
        Ok(())
    }

    /// Resolve a choice against the menu that issued it, including the return
    /// from the shared connection form.
    fn action(&self, value: &str) -> crate::Result<Action> {
        if let Some((menu, id)) = value.split_once(":saved:") {
            if menu != self.menu
                || !self
                    .actions
                    .iter()
                    .any(|a| matches!(a, Action::AddConnection))
            {
                return Err("Reopen /voice settings".into());
            }
            return Ok(Action::Connection(id.to_owned()));
        }
        let (menu, index) = value.rsplit_once(':').ok_or("Reopen /voice settings")?;
        let index: usize = index.parse()?;
        if menu != self.menu {
            return Err("Reopen /voice settings".into());
        }
        self.actions
            .get(index)
            .cloned()
            .ok_or_else(|| "Reopen /voice settings".into())
    }

    /// None opens the shared provider form while keeping this editor active.
    pub fn choose(&mut self, dir: &Path, value: &str) -> crate::Result<Option<Event>> {
        // Keep the original menu usable if a device or provider vanished while it was open.
        let event = match self.action(value)? {
            Action::Home => self.home(),
            Action::Agents | Action::BackToAgents => self.agents(),
            Action::Open(id) => self.agent_menu(id)?,
            Action::New => {
                if self.saved.value.agents.len() >= 128 {
                    return Err("Voice agent profile limit reached".into());
                }
                self.draft = Some((Uuid::new_v4().to_string(), VoiceAgent::default()));
                self.pick_connection(dir)?
            }
            Action::AddConnection => return Ok(None),
            Action::BackToAgent => {
                if let Some((id, _)) = &self.draft
                    && self.saved.value.agents.contains_key(id)
                {
                    self.agent_menu(id.clone())?
                } else {
                    self.pick_connection(dir)?
                }
            }
            Action::ActiveCatalog(step) => {
                self.edit_active()?;
                self.catalog(&voice_connections(dir)?, step)?
            }
            Action::SetCaptions(enable) => self.set_captions(dir, enable)?,
            Action::ActiveConnection => self.active_connections(dir)?,
            Action::Unavailable(reason) => self.connections(&voice_connections(dir)?, reason)?,
            Action::Connections => self.pick_connection(dir)?,
            Action::Connection(id) => self.use_connection(dir, &id)?,
            Action::Models => self.catalog(&voice_connections(dir)?, Catalog::Model)?,
            Action::Model(model) => {
                self.edit()?.select_model(model);
                self.save_agent(dir)?
            }
            Action::ModelThenVoice(model) => {
                self.edit()?.select_model(model);
                self.catalog(&voice_connections(dir)?, Catalog::Voice)?
            }
            Action::Voices => self.catalog(&voice_connections(dir)?, Catalog::Voice)?,
            Action::Voice(voice) => {
                self.edit()?.voice = voice;
                let new = self
                    .draft
                    .as_ref()
                    .is_some_and(|(id, _)| !self.saved.value.agents.contains_key(id));
                if new {
                    self.name()?
                } else {
                    self.save_agent(dir)?
                }
            }
            Action::Name => self.name()?,
            Action::Select => {
                let (id, agent) = self.draft.as_ref().ok_or("Reopen the voice agent")?;
                let (adapter, _) = provider::resolve(agent, &voice_connections(dir)?)?;
                agent.validate(adapter)?;
                let mut next = self.saved.value.clone();
                next.selected = Some(id.clone());
                self.saved.save(next)?;
                self.agents()
            }
            Action::Devices(device) => self.devices(device),
            Action::Device(device, id) => {
                let mut next = self.saved.value.clone();
                match device {
                    Device::Input => next.input = id,
                    Device::Output => next.output = id,
                }
                self.saved.save(next)?;
                self.home()
            }
            Action::Delete => {
                let agent = self.editing()?;
                self.list(
                    format!("Delete {}?", agent.name),
                    vec![
                        row(Action::BackToAgent, "Cancel", "Keep this profile"),
                        row(
                            Action::ConfirmDelete,
                            "Delete voice agent",
                            "Keep conversation history",
                        ),
                    ],
                )
            }
            Action::ConfirmDelete => {
                let (id, _) = self.draft.as_ref().ok_or("Reopen the voice agent")?;
                let mut next = self.saved.value.clone();
                next.agents.remove(id);
                if next.selected.as_ref() == Some(id) {
                    next.selected = None;
                }
                self.saved.save(next)?;
                self.agents()
            }
        };
        Ok(Some(event))
    }
}
