//! The same choice lists and named profiles as /agents. A draft is private to one editor.
use super::{Device, Settings, VoiceAgent};
use crate::{
    profiles::voice_connections,
    storage::document::Document,
    voice::provider::{self, Adapter, Connections},
};
use roomkit_tui::protocol::{Choice, Event, FieldKind, FormField, FormSpec, FormValues};
use std::path::Path;
use uuid::Uuid;

pub(crate) struct Editor {
    saved: Document<Settings>,
    room: String,
    menu: String,
    actions: Vec<Action>,
    draft: Option<(String, VoiceAgent)>,
    form: Option<String>,
}

#[derive(Clone)]
enum Action {
    Home,
    Agents,
    Open(String),
    New,
    Select,
    Name,
    Connections,
    Models,
    Voices,
    Connection(Option<String>),
    Model(String),
    ModelThenVoice(String),
    Voice(String),
    Devices(Device),
    Device(Device, Option<String>),
    Providers,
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

impl Editor {
    pub fn open(dir: &Path, room: &str) -> crate::Result<Self> {
        Ok(Self {
            saved: Settings::load(dir)?,
            room: room.into(),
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
                (
                    action,
                    Choice::new(format!("{}:{i}", self.menu), label).with_description(description),
                )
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
        let mut rows = vec![row(Action::Agents, "Voice agents", agent)];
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
        rows.push(row(
            Action::Providers,
            "Provider connections",
            "Manage API keys and endpoints in /providers",
        ));
        self.list("Voice settings", rows)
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
        let rows = vec![
            row(
                Action::Select,
                "Select agent",
                format!("{} · {}", agent.model, agent.voice),
            ),
            row(
                Action::Connections,
                "Change connection",
                agent
                    .connection
                    .as_deref()
                    .unwrap_or("Automatic (OpenAI API)"),
            ),
            row(Action::Models, "Change model", &agent.model),
            row(Action::Voices, "Change speaking voice", &agent.voice),
            row(Action::Name, "Rename agent", &agent.name),
            row(Action::Delete, "Delete agent", "Remove this voice profile"),
            row(Action::Agents, "Back", "Voice agents"),
        ];
        let title = agent.name.clone();
        self.draft = Some((id, agent));
        Ok(self.list(title, rows))
    }

    fn connections(&mut self, profiles: &Connections) -> crate::Result<Event> {
        let agent = self.editing()?;
        let automatic = VoiceAgent {
            connection: None,
            ..agent.clone()
        };
        let automatic_choice = match provider::resolve(&automatic, profiles) {
            Ok((_, Some(p))) => Some((
                Action::Connection(None),
                format!("Saved connection · {}", p.label),
            )),
            Ok((_, None))
                if std::env::var("OPENAI_API_KEY").is_ok_and(|s| !s.trim().is_empty()) =>
            {
                Some((Action::Connection(None), "Using OPENAI_API_KEY".into()))
            }
            Ok((_, None)) => Some((
                Action::Providers,
                "No OpenAI API key available · open /providers to add a connection".into(),
            )),
            Err(_) => None,
        };
        let mut rows: Vec<Row> = automatic_choice
            .into_iter()
            .map(|(action, source): (Action, String)| {
                row(
                    action,
                    marked(agent.connection.is_none(), "Automatic (OpenAI API)"),
                    source,
                )
            })
            .collect();
        rows.extend(
            profiles
                .values()
                .filter(|p| Adapter::for_connection(p).is_some())
                .map(|p| {
                    row(
                        Action::Connection(Some(p.id.clone())),
                        marked(agent.connection.as_ref() == Some(&p.id), &p.label),
                        format!("{} · requires the GPT-Live endpoint", p.base_url),
                    )
                }),
        );
        rows.push(row(
            Action::Providers,
            "Manage provider connections",
            "Open /providers to add an OpenAI API key",
        ));
        Ok(self.list("Voice agent · choose a connection", rows))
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
        let rows = choices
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
                agent.connection.as_deref().unwrap_or("Automatic"),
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
        let (id, agent) = self.draft.as_ref().ok_or("Reopen the voice agent")?;
        let (adapter, _) = provider::resolve(agent, &voice_connections(dir)?)?;
        agent.validate(adapter)?;
        let mut next = self.saved.value.clone();
        if next.agents.insert(id.clone(), agent.clone()).is_none() {
            next.selected = Some(id.clone());
        }
        self.saved.save(next)?;
        Ok(self.agents())
    }

    /// A choice belongs to the visible menu and can be used only in that menu.
    /// None transfers the original request to the existing /providers manager.
    pub fn choose(&mut self, dir: &Path, value: &str) -> crate::Result<Option<Event>> {
        let (menu, index) = value.rsplit_once(':').ok_or("Reopen /voice settings")?;
        let index: usize = index.parse()?;
        if menu != self.menu || index >= self.actions.len() {
            return Err("Reopen /voice settings".into());
        }
        // Keep the original menu usable if a device or provider vanished while it was open.
        let action = self.actions[index].clone();
        let event = match action {
            Action::Home => self.home(),
            Action::Agents => self.agents(),
            Action::Open(id) => self.agent_menu(id)?,
            Action::New => {
                if self.saved.value.agents.len() >= 128 {
                    return Err("Voice agent profile limit reached".into());
                }
                self.draft = Some((Uuid::new_v4().to_string(), VoiceAgent::default()));
                self.connections(&voice_connections(dir)?)?
            }
            Action::Providers => return Ok(None),
            Action::Connections => self.connections(&voice_connections(dir)?)?,
            Action::Connection(id) => {
                self.edit()?.connection = id;
                self.catalog(&voice_connections(dir)?, Catalog::ModelThenVoice)?
            }
            Action::Models => self.catalog(&voice_connections(dir)?, Catalog::Model)?,
            Action::Model(model) => {
                self.edit()?.model = model;
                self.save_agent(dir)?
            }
            Action::ModelThenVoice(model) => {
                self.edit()?.model = model;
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
                let (id, agent) = self.draft.as_ref().ok_or("Reopen the voice agent")?;
                self.list(
                    format!("Delete {}?", agent.name),
                    vec![
                        row(Action::Open(id.clone()), "Cancel", "Keep this profile"),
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
