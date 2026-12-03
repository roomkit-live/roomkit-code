//! Actions on Hub downloads and installed GGUFs. Model changes always require a choice.
use super::*;
use crate::local_models::{cache::Cache, hub::ModelFile};
use roomkit_tui::protocol::PanelSpec;

pub(in crate::profiles) struct Removal {
    room: String,
    agent: String,
    token: String,
    file: ModelFile,
}

impl Removal {
    fn belongs_to(&self, current: &SessionConfig) -> bool {
        self.room == current.room.as_str() && self.agent == current.agent.as_str()
    }
}

impl Profiles {
    pub(crate) async fn manage_downloads(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        args: &str,
    ) -> Result<CommandResult, String> {
        if let Some(token) = args.strip_prefix("confirm-remove ") {
            let pending = self.state.lock().await.pending.take_if(|p| {
                matches!(p, PendingUi::RemoveModel(removal) if removal.belongs_to(&current) && removal.token == token)
            });
            let Some(PendingUi::RemoveModel(removal)) = pending else {
                return Err("Open the model and confirm its removal again".into());
            };
            let cache = Cache::locate()?;
            self.remove_model(&cache, &removal.file).await?;
            self.local_models.downloads.forget(&removal.file);
            return Ok(installed(&current, &cache));
        }
        let downloads = &self.local_models.downloads;
        if args == "close" {
            self.state.lock().await.pending.take_if(
                |p| matches!(p, PendingUi::RemoveModel(removal) if removal.belongs_to(&current)),
            );
            return Ok(CommandResult::Events(Vec::new()));
        }
        self.state.lock().await.pending = None;
        if args.is_empty() {
            return Ok(panel(&current, downloads.panel()));
        }
        let cache = Cache::locate()?;
        if args == "installed" {
            return Ok(installed(&current, &cache));
        }
        let (action, value) = args.split_once(' ').ok_or("Unknown download action")?;
        if action == "cancel" {
            downloads.cancel(value)?;
            return Ok(panel(&current, downloads.panel()));
        }
        self.installed_action(kit, current, &cache, action, value)
            .await
    }

    async fn installed_action(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        cache: &Cache,
        action: &str,
        value: &str,
    ) -> Result<CommandResult, String> {
        let file = ModelFile::parse(value)
            .filter(|_| value.len() <= 256)
            .ok_or("Invalid model selection")?;
        if !cache.installed(&file) {
            return Err("This model is no longer installed. Open /downloads to refresh.".into());
        }
        match action {
            "details" => Ok(panel(&current, model_panel(&file, None))),
            "remove" => {
                let token = uuid::Uuid::new_v4().to_string();
                let result = panel(&current, model_panel(&file, Some(&token)));
                self.state.lock().await.pending = Some(PendingUi::RemoveModel(Removal {
                    room: current.room.to_string(),
                    agent: current.agent.to_string(),
                    file,
                    token,
                }));
                Ok(result)
            }
            "use" => {
                if self.resources.compactions.turning(current.room.as_str()) {
                    return Err(
                        "Wait for the current turn to finish before switching models".into(),
                    );
                }
                self.local_action(kit, current, "model", &format!("- use {value}"))
                    .await
            }
            _ => Err("Unknown download action".into()),
        }
    }

    async fn remove_model(&self, cache: &Cache, file: &ModelFile) -> Result<(), String> {
        let mut state = self.state.lock().await;
        let _lease = super::store::edit_lease(&self.state_dir)?;
        state.reload_agents()?;
        state.reload_providers()?;
        let local_providers: std::collections::BTreeSet<_> = state
            .providers
            .value
            .profiles
            .values()
            .filter(|provider| provider.kind == crate::providers::ProviderKind::LlamaCpp)
            .map(|provider| provider.id.clone())
            .collect();
        let current = state.project.path().to_owned();
        let mut models: Vec<_> = state
            .agents()
            .into_iter()
            .filter(|(agent, _)| local_providers.contains(&agent.provider))
            .map(|(agent, _)| agent.model)
            .collect();
        models.extend(
            state
                .runtime
                .running
                .iter()
                .filter_map(|((_, id), running)| {
                    state
                        .agent(id)
                        .filter(|agent| local_providers.contains(&agent.provider))
                        .map(|_| running.model.clone())
                }),
        );
        drop(state);
        let active = self.local_models.removal_guard().await;
        crate::sync::blocking(|| {
            let installed = cache.path(file).canonicalize().map_err(|e| e.to_string())?;
            let used = |model: &str, workspace: Option<&std::path::Path>| -> Result<bool, String> {
                if model == file.id() {
                    return Ok(true);
                }
                let candidate = if model.starts_with("hf://") {
                    None
                } else if model.ends_with(".gguf") {
                    let path = std::path::Path::new(model);
                    if workspace.is_none() && path.is_relative() && !model.starts_with("~/") {
                        return Err(format!(
                            "Another project selects the relative GGUF path {model}. Set an absolute path there before removing cached weights."
                        ));
                    }
                    crate::local_models::resolve(model, workspace.unwrap_or(&self.workspace))
                        .ok()
                        .map(PathBuf::from)
                } else if model.split(':').next() == Some(file.repo.as_str()) {
                    cache.reference(model)
                } else {
                    None
                };
                Ok(
                    candidate.and_then(|path| path.canonicalize().ok()).as_ref()
                        == Some(&installed),
                )
            };
            if let Some(active) = active.as_ref()
                && used(
                    roomkit_ai::AiProvider::model_name(active.server.as_ref()),
                    Some(&self.workspace),
                )?
            {
                return Err("This model is loaded by the local inference server".into());
            }
            let selected =
                "This model is selected by an agent or conversation. Select another model first.";
            for model in models {
                if used(&model, Some(&self.workspace))? {
                    return Err(selected.into());
                }
            }
            for project in super::catalog::project_files(&self.state_dir.join("projects"))? {
                if project.path() == current {
                    continue;
                }
                for agent in project.value.agents.values() {
                    if local_providers.contains(&agent.provider) && used(&agent.model, None)? {
                        return Err(selected.into());
                    }
                }
            }
            cache.remove(file)
        })
    }
}

fn installed(current: &SessionConfig, cache: &Cache) -> CommandResult {
    let entries: Vec<_> = crate::sync::blocking(|| cache.models())
        .into_iter()
        .map(|file| {
            choice(
                format!("details {}", file.id()),
                &file.name,
                format!("{} · {}", file.repo, &file.revision[..12]),
            )
        })
        .collect();
    let title = if entries.is_empty() {
        "No installed GGUF models"
    } else {
        "Installed GGUF models"
    };
    choices(current, "downloads", title, entries)
}

fn model_panel(file: &ModelFile, confirmation: Option<&str>) -> PanelSpec {
    let id = file.id();
    let detail = format!("{}\n{} · {}", file.name, file.repo, file.revision);
    let (title, body, actions) = if let Some(token) = confirmation {
        (
            "Delete this model?",
            format!(
                "{detail}\n\nRemove this quantization and its unshared weights from the Hugging Face cache on this machine."
            ),
            vec![
                Choice::new(format!("details {id}"), "Keep model"),
                Choice::new(format!("confirm-remove {token}"), "Delete from disk"),
            ],
        )
    } else {
        (
            "Installed model",
            detail,
            vec![
                Choice::new(format!("use {id}"), "Use in this conversation"),
                Choice::new(format!("remove {id}"), "Delete from disk…"),
            ],
        )
    };
    PanelSpec::new("installed-gguf", "downloads", title, body)
        .with_actions(actions)
        .with_dismiss("close")
}

fn panel(current: &SessionConfig, panel: PanelSpec) -> CommandResult {
    CommandResult::Events(vec![Event::Panel {
        conversation: current.room.as_str().into(),
        panel,
    }])
}
