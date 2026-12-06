//! Terminal editor for the pool settings of this workspace on this machine.
use super::{PendingUi, ProfileStore, Profiles, State};
use crate::{
    remote::pool::{self, WorkerArgs, settings::PoolSettings},
    storage::document::Document,
};
use roomkit::RoomKit;
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::{
    Choice, Command, Event, FieldKind, FormField, FormSpec, FormValues, Request,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};
mod live;

/// Executor connections for this launch. Reading inventory or inspecting a pool
/// does not acquire the profile edit lock.
pub(crate) struct Service {
    pub(crate) coordinator: Option<std::sync::Arc<pool::Coordinator>>,
    pub(crate) worker: Option<pool::Inventory>,
}

impl Service {
    pub(super) fn open(
        settings: &crate::config::Settings,
        tasks: &std::sync::Arc<crate::delegation::Tasks>,
    ) -> Result<Self, String> {
        Ok(Self {
            coordinator: pool::Coordinator::for_launch(settings, tasks)
                .map_err(|e| e.to_string())?,
            worker: pool::Inventory::for_worker(settings).map_err(|e| e.to_string())?,
        })
    }

    pub(crate) fn active(&self) -> Option<std::sync::Arc<pool::Scheduler>> {
        self.coordinator.as_ref()?.active()
    }

    pub(super) fn inventory(&self) -> Option<pool::Inventory> {
        self.active()
            .map(|pool| pool.inventory())
            .or_else(|| self.worker.clone())
    }
}

pub(super) struct Pending {
    room: String,
    id: String,
    document: Document<PoolSettings>,
    profiles: ProfileNames,
}

impl Profiles {
    pub(crate) async fn executors(
        &self,
        kit: &RoomKit<SqliteStore>,
        request: Request,
        current: &SessionConfig,
    ) -> Result<CommandResult, String> {
        match request.command {
            Command::Invoke { arguments, .. } if arguments.trim() == "configure" => {
                self.open_executor_form(current).await
            }
            Command::Invoke { arguments, .. } => {
                if arguments.trim() != "dismiss" {
                    self.state.lock().await.pending = None;
                }
                pool::panel(
                    self.executors.active().as_deref(),
                    current,
                    arguments.trim(),
                )
                .await
            }
            Command::SubmitForm { form, values, .. } => {
                self.save_executor_form(kit, current, &form, &values).await
            }
            _ => Err("Unsupported executor request".into()),
        }
    }
    async fn open_executor_form(&self, current: &SessionConfig) -> Result<CommandResult, String> {
        let document = PoolSettings::open(&self.state_dir, &self.workspace)?;
        let mut state = self.state.lock().await;
        let available = ProfileNames::new(
            state
                .store
                .agents()
                .into_iter()
                .map(|(agent, _)| (agent.id, agent.label)),
        );
        let id = uuid::Uuid::new_v4().to_string();
        let mut effective = document.value.clone();
        if let Some(active) = self.executors.active() {
            effective.schedule = true;
            effective.group = Some(active.group().to_owned());
        }
        let form = editor(&id, &effective, &available);
        state.pending = Some(PendingUi::Executor(Pending {
            room: current.room.to_string(),
            id,
            document,
            profiles: available,
        }));
        Ok(CommandResult::Events(vec![Event::Form {
            conversation: current.room.as_str().into(),
            form,
        }]))
    }
    async fn save_executor_form(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: &SessionConfig,
        form: &str,
        values: &FormValues,
    ) -> Result<CommandResult, String> {
        fn pending<'a>(
            state: &'a State,
            room: &str,
            form: &str,
        ) -> Result<&'a Pending, &'static str> {
            match &state.pending {
                Some(PendingUi::Executor(p)) if p.id == form && p.room == room => Ok(p),
                _ => Err("Reopen /executors configure before saving"),
            }
        }
        let room = current.room.as_str();
        let saved = {
            let state = self.state.lock().await;
            let draft = pending(&state, room, form)?;
            let saved = submitted(&draft.document.value, values, &draft.profiles)?;
            validate_profiles(&state.store, &saved)?;
            saved
        };
        // Redis is reached with the profiles unlocked: the sidebar and the
        // other profile commands do not wait on it.
        let connected =
            live::Connected::open(&self.executors, &self.resources.tasks, &saved).await?;
        let mut state = self.state.lock().await;
        // The form may have been closed or reopened meanwhile.
        let lease = state.store.edit_lease();
        let checked = match (lease.as_ref(), pending(&state, room, form)) {
            (Err(error), _) => Err(error.to_string()),
            (Ok(_), Ok(_)) => state
                .reload_agents()
                .and_then(|()| validate_profiles(&state.store, &saved)),
            (_, Err(error)) => Err(error.to_owned()),
        };
        if let Err(error) = checked {
            if let Some(connected) = connected {
                connected.discard().await;
            }
            return Err(error);
        }
        let change = match connected {
            Some(connected) => match live::Change::prepare(self, &state, connected).await {
                Ok(change) => Some(change),
                Err((error, connected)) => {
                    connected.discard().await;
                    return Err(error);
                }
            },
            None => None,
        };
        let notice = live::save(self, kit, &mut state, saved, change).await?;
        Ok(CommandResult::Events(vec![Event::Notice {
            error: false,
            conversation: current.room.as_str().into(),
            text: notice.into(),
        }]))
    }
}

fn validate_profiles(store: &ProfileStore, saved: &PoolSettings) -> Result<(), String> {
    if saved.schedule && store.agent(crate::names::REMOTE_AGENT).is_some() {
        return Err(format!(
            "Rename the local agent {} before enabling the pool",
            crate::names::REMOTE_AGENT
        ));
    }
    for id in &saved.worker.worker_profile {
        if store.agent(id).is_none() {
            return Err(format!(
                "Unknown local profile {id}; configure it in /agents"
            ));
        }
    }
    Ok(())
}

fn text(name: &str, title: &str, value: &str, help: &str) -> FormField {
    FormField::new(name, title, FieldKind::Text)
        .with_value(value)
        .with_help(help)
}

/// Resolve names against the choices shown when the form opened. IDs remain valid inputs.
#[derive(Default)]
struct ProfileNames(Vec<(String, String)>);

impl ProfileNames {
    fn new(agents: impl Iterator<Item = (String, String)>) -> Self {
        let mut agents: Vec<_> = agents.collect();
        let mut counts = std::collections::HashMap::new();
        for (id, label) in &agents {
            *counts.entry(label.clone()).or_insert(0) += 1;
            if id != label {
                *counts.entry(id.clone()).or_insert(0) += 1;
            }
        }
        for (id, label) in &mut agents {
            if label.is_empty()
                || label.trim() != label
                || label.contains(',')
                || counts[label] != 1
            {
                label.clone_from(id);
            }
        }
        Self(agents)
    }

    fn names(&self, ids: &[String]) -> String {
        let labels = ids
            .iter()
            .map(|id| {
                self.0
                    .iter()
                    .find(|(key, _)| key == id)
                    .map_or(id, |(_, label)| label)
                    .as_str()
            })
            .collect::<Vec<_>>()
            .join(", ");
        // Long display names can exceed the terminal's form field limit.
        if labels.len() > 8192 {
            ids.join(",")
        } else {
            labels
        }
    }

    fn ids(&self, names: &str) -> String {
        names
            .split(',')
            .map(str::trim)
            .map(|name| {
                self.0
                    .iter()
                    .find(|(_, label)| label == name)
                    .map_or(name, |(id, _)| id)
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn help(&self) -> String {
        let mut hint = "Leave blank to serve the selected agent, or enter profile names separated by commas. The first is the default.".to_owned();
        if !self.0.is_empty() {
            hint.push_str(" Available: ");
            for (i, (_, label)) in self.0.iter().enumerate() {
                if hint.len() + label.len() > 990 {
                    hint.push('…');
                    break;
                }
                if i > 0 {
                    hint.push_str(", ");
                }
                hint.push_str(label);
            }
        }
        hint
    }
}

fn editor(id: &str, saved: &PoolSettings, profiles: &ProfileNames) -> FormSpec {
    let worker = &saved.worker;
    let url_help = if saved.url.is_some() {
        "A private URL is saved. Leave blank to keep it, enter - to forget it. ROOMKIT_EXECUTOR_REDIS_URL takes priority."
    } else {
        "Optional redis:// or rediss:// URL, stored privately. ROOMKIT_EXECUTOR_REDIS_URL takes priority."
    };
    let fields = vec![
        FormField::new(
            "schedule",
            "Schedule remote tasks",
            FieldKind::Choice {
                choices: vec![Choice::new("off", "Off"), Choice::new("on", "On")],
            },
        )
        .with_value(if saved.schedule { "on" } else { "off" }),
        text(
            "group",
            "Pool group",
            saved.group.as_deref().unwrap_or(""),
            "Use the same group on the coordinator and its workers.",
        ),
        FormField::new("url", "Redis connection URL", FieldKind::Secret).with_help(url_help),
        text(
            "name",
            "Local worker name",
            worker.configured_name(),
            "Blank uses the hostname. Start this worker with roomkit-code --executor.",
        ),
        text(
            "slots",
            "Concurrent worker slots",
            &worker.slots().to_string(),
            "1–256 simultaneous tasks.",
        ),
        text(
            "labels",
            "Placement labels",
            &worker.label_text(),
            "Comma-separated key=value pairs, for example role=review.",
        ),
        text(
            "profiles",
            "Local agent profiles",
            &profiles.names(&worker.worker_profile),
            &profiles.help(),
        ),
        text(
            "host",
            "Physical host OS",
            worker.host_os().unwrap_or(""),
            "Optional when running in a container or VM. The worker detects its execution OS.",
        ),
    ];
    FormSpec::new(
        id,
        "executors",
        "Executor settings · This workspace",
        fields,
    ).with_description("Enable scheduling to send tasks to the pool. Worker settings apply when you start roomkit-code --executor on this machine.")
}

fn submitted(
    previous: &PoolSettings,
    values: &FormValues,
    profiles: &ProfileNames,
) -> Result<PoolSettings, String> {
    let field = |name| {
        values
            .get(name)
            .map(str::trim)
            .ok_or_else(|| format!("Missing executor field {name}"))
    };
    let schedule = match field("schedule")? {
        "on" => true,
        "off" => false,
        _ => return Err("Choose On or Off for scheduling".into()),
    };
    let group = field("group")?;
    let url = match values.get("url").unwrap_or("").trim() {
        "" => previous.url.clone(),
        "-" => None,
        url => Some(url.to_owned()),
    };
    let saved = PoolSettings {
        group: (!group.is_empty()).then(|| group.to_owned()),
        schedule,
        url,
        worker: WorkerArgs::from_fields(
            field("name")?,
            field("slots")?,
            field("labels")?,
            &profiles.ids(field("profiles")?),
            field("host")?,
        )?,
    };
    saved.validate()?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> FormValues {
        [
            ("schedule", "off"),
            ("group", ""),
            ("url", ""),
            ("name", ""),
            ("slots", "1"),
            ("labels", ""),
            ("profiles", ""),
            ("host", ""),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn worker_profile_names_preserve_order_and_ambiguous_profiles_use_ids() {
        let agents = [
            ("a", "Review"),
            ("b", "Build"),
            ("c", "Team"),
            ("d", "Team"),
            ("e", "b"),
            ("f", "Name, suffix"),
        ];
        let profiles = ProfileNames::new(
            agents
                .into_iter()
                .map(|(id, name)| (id.into(), name.into())),
        );
        let selected: Vec<String> = ["b", "a", "d", "e", "f"].map(String::from).into();
        assert_eq!(profiles.names(&selected), "Build, Review, d, e, f");
        assert_eq!(profiles.ids(&profiles.names(&selected)), "b,a,d,e,f");
        assert_eq!(profiles.ids("a, Build"), "a,b");
    }

    #[test]
    fn private_endpoint_is_masked_retained_replaced_and_cleared() -> Result<(), String> {
        let mut values = fields();
        let original = "redis://:fixture-password@localhost/";
        values.insert("url", original);
        let saved = submitted(&PoolSettings::default(), &values, &ProfileNames::default())?;
        let form = editor("id", &saved, &ProfileNames::default());
        let url = form
            .fields
            .iter()
            .find(|field| field.name == "url")
            .ok_or("missing URL")?;
        assert!(matches!(url.kind, FieldKind::Secret) && url.value.is_empty());
        assert!(
            !serde_json::to_string(&form)
                .map_err(|e| e.to_string())?
                .contains("fixture-password")
        );
        values.insert("url", "");
        assert_eq!(
            submitted(&saved, &values, &ProfileNames::default())?
                .url
                .as_deref(),
            Some(original)
        );
        values.insert("url", "-");
        assert!(
            submitted(&saved, &values, &ProfileNames::default())?
                .url
                .is_none()
        );
        values.insert("url", "redis://localhost:6380/");
        assert_eq!(
            submitted(&saved, &values, &ProfileNames::default())?
                .url
                .as_deref(),
            Some("redis://localhost:6380/")
        );
        Ok(())
    }

    #[test]
    fn invalid_submission_cannot_enable_scheduling_or_advertise_invalid_resources() {
        for (key, value) in [
            ("schedule", "on"),
            ("slots", "0"),
            ("slots", "257"),
            ("url", "https://bad.invalid"),
            ("labels", "role=qa,role=review"),
            ("profiles", "reader, reader"),
            ("group", "not/a/group"),
        ] {
            let mut values = fields();
            values.insert(key, value);
            assert!(
                submitted(&PoolSettings::default(), &values, &ProfileNames::default()).is_err(),
                "{key}"
            );
        }
    }
}
