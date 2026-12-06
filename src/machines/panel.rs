//! The same host-owned machine settings panel serves the terminal and desktop.
use super::{Connection, Machines, Target};
use crate::sync::lock;
use roomkit_tools_computer_use::ComputerBackend;
use roomkit_tui::protocol::{
    Choice, Command, Event, FieldKind, FormField, FormSpec, FormValues, PanelSpec, Request,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};

impl Machines {
    pub(crate) async fn panel(
        &self,
        current: &SessionConfig,
        request: Request,
    ) -> Result<CommandResult, String> {
        let room = current.room.as_str();
        let scope = (room.to_owned(), current.agent.to_string());
        let event = match request.command {
            Command::SubmitForm { form, values, .. } => {
                self.connect(scope, &form, &values)?;
                self.directory(current)?
            }
            Command::Invoke { arguments, .. } => {
                let action = arguments.trim();
                lock(&self.forms).remove(&scope);
                if action == "add" || action == "launcher" {
                    let form = add_form(action);
                    lock(&self.forms).insert(scope, form.id.clone());
                    Event::Form {
                        conversation: room.into(),
                        form,
                    }
                } else if action == "disconnect" {
                    self.select(scope, None);
                    self.directory(current)?
                } else if let Some((verb, id)) = action.split_once(':') {
                    let target = self
                        .targets()?
                        .into_iter()
                        .chain(self.selection(&scope).target)
                        .find(|t| t.id == id)
                        .ok_or("This machine is no longer available.")?;
                    match verb {
                        "open" => details(room, &target),
                        "use" => {
                            self.valid(&target)?;
                            self.select(scope, Some(target));
                            self.directory(current)?
                        }
                        "test" => {
                            self.valid(&target)?;
                            target
                                .driver
                                .check()
                                .await
                                .map_err(|e| format!("{}: {e}", target.label))?;
                            Event::Notice {
                                error: false,
                                conversation: room.into(),
                                text: format!(
                                    "{} answered the desktop connection test.",
                                    target.label
                                ),
                            }
                        }
                        "remove" if target.saved.is_some() => Event::Panel {
                            conversation: room.into(),
                            panel: PanelSpec::new(
                                uuid::Uuid::new_v4().to_string(),
                                "machines",
                                "Remove saved machine?",
                                target.label,
                            )
                            .with_actions(vec![
                                Choice::new(format!("confirm:{id}"), "Remove machine"),
                                Choice::new("list", "Cancel"),
                            ])
                            .with_dismiss("list"),
                        },
                        "confirm" if target.saved.is_some() => {
                            let mut doc = self.document()?;
                            let mut catalog = doc.value.clone();
                            catalog.remove(id);
                            doc.save(catalog)?;
                            for selection in lock(&self.grants).values_mut() {
                                if selection.target.as_ref().is_some_and(|t| t.id == id) {
                                    selection.set(None);
                                }
                            }
                            self.directory(current)?
                        }
                        _ => return Err("Unknown machine action.".into()),
                    }
                } else {
                    self.directory(current)?
                }
            }
            _ => return Err("Unsupported machine request.".into()),
        };
        Ok(CommandResult::Events(vec![event]))
    }

    fn connect(&self, scope: super::Scope, form: &str, values: &FormValues) -> Result<(), String> {
        let mut forms = lock(&self.forms);
        if forms.get(&scope).map(String::as_str) != Some(form) {
            return Err("Reopen the machine form before saving.".into());
        }
        let spec = connection(form, values)?;
        let remember = match values.get("remember") {
            Some("save") => true,
            Some("once") => false,
            _ => return Err("Choose whether to save this machine.".into()),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let target = Target::connection(id.clone(), &spec, remember)?;
        if remember {
            let mut doc = self.document()?;
            let mut catalog = doc.value.clone();
            if catalog.len() >= 128 {
                return Err("Remove a saved machine before adding another.".into());
            }
            catalog.insert(id, spec);
            doc.save(catalog)?;
        }
        forms.remove(&scope);
        self.select(scope, Some(target));
        Ok(())
    }

    fn directory(&self, current: &SessionConfig) -> Result<Event, String> {
        let scope = (current.room.to_string(), current.agent.to_string());
        let chosen = self.selection(&scope).target;
        let mut targets = self.targets()?;
        if let Some(t) = chosen.as_ref()
            && t.saved.is_none()
            && !targets.iter().any(|row| row.id == t.id)
        {
            targets.push(t.clone());
        }
        let mut choices: Vec<_> = targets
            .iter()
            .map(|t| {
                let status = if chosen.as_ref().is_some_and(|c| c.id == t.id) {
                    "Selected for this agent and conversation"
                } else if !t.driver.is_available() {
                    "Launcher unavailable"
                } else {
                    "Desktop connection"
                };
                Choice::new(format!("open:{}", t.id), &t.label).with_description(status)
            })
            .collect();
        choices.push(Choice::new("add", "Connect a Cua Space"));
        choices.push(Choice::new("launcher", "Add a custom Cua launcher"));
        if chosen.is_some() {
            choices.push(Choice::new("disconnect", "Clear the desktop selection"));
        }
        Ok(Event::Choices {
            conversation: current.room.as_str().into(),
            command: "machines".into(),
            title: "Machines · desktop access".into(),
            choices,
        })
    }
}

fn details(room: &str, target: &Target) -> Event {
    let mut actions = vec![
        Choice::new(
            format!("use:{}", target.id),
            "Use for this agent in this conversation",
        ),
        Choice::new(format!("test:{}", target.id), "Test connection"),
    ];
    if target.saved.is_some() {
        actions.push(Choice::new(
            format!("remove:{}", target.id),
            "Remove saved machine",
        ));
    }
    actions.push(Choice::new("list", "All machines"));
    let panel = PanelSpec::new(
        uuid::Uuid::new_v4().to_string(),
        "machines",
        &target.label,
        "Enabled desktop tools can observe or operate this machine. Shell and file tools continue to use the agent's workspace.",
    )
    .with_actions(actions)
    .with_dismiss("list");
    Event::Panel {
        conversation: room.into(),
        panel,
    }
}

fn add_form(action: &str) -> FormSpec {
    let mut fields = vec![FormField::new("label", "Machine name", FieldKind::Text)];
    if action == "add" {
        fields.push(
            FormField::new("space", "Cua Space name or reference", FieldKind::Text)
                .with_help("For example local:ubuntu. The host uses the cua CLI."),
        );
    } else {
        fields.push(FormField::new(
            "command",
            "Launcher executable",
            FieldKind::Text,
        ));
        fields.push(
            FormField::new("args", "Arguments (JSON array)", FieldKind::Text)
                .with_value(r#"["mcp"]"#),
        );
    }
    fields.push(
        FormField::new(
            "remember",
            "Keep this connection",
            FieldKind::Choice {
                choices: vec![
                    Choice::new("save", "Save to Machines"),
                    Choice::new("once", "Only this conversation"),
                ],
            },
        )
        .with_value("save"),
    );
    FormSpec::new(
        format!("{action}:{}", uuid::Uuid::new_v4()),
        "machines",
        "Connect a desktop",
        fields,
    )
    .with_dismiss("list")
}

fn connection(form: &str, values: &FormValues) -> Result<Connection, String> {
    let label = values.get("label").unwrap_or("").trim().to_owned();
    if form.starts_with("add:") {
        let space = values.get("space").unwrap_or("").trim().to_owned();
        Ok(Connection::CuaSpace {
            label: if label.is_empty() {
                space.clone()
            } else {
                label
            },
            space,
        })
    } else {
        let args = serde_json::from_str(values.get("args").unwrap_or("[]"))
            .map_err(|_| "Use a JSON array of individual launcher arguments.")?;
        Ok(Connection::CuaLauncher {
            label,
            command: values.get("command").unwrap_or("").trim().into(),
            args,
        })
    }
}
