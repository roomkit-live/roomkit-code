//! Actions on Hub downloads and installed GGUFs. Model changes always require a choice.
use super::*;
use crate::local_models::{
    cache::Cache,
    hub::ModelFile,
    mirai::{self, Checkpoint},
};
use roomkit_tui::protocol::{ModelLibraryEntry as Entry, PanelSpec};

enum Installed {
    Gguf(ModelFile),
    Mirai(Checkpoint, Vec<String>),
}

pub(in crate::profiles) struct Removal {
    room: String,
    agent: String,
    token: String,
    file: Installed,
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
            return match removal.file {
                Installed::Gguf(file) => {
                    let cache = Cache::locate()?;
                    self.remove_model(&cache, &file).await?;
                    self.local_models.downloads.forget(&file.id());
                    Ok(installed(&current, &cache))
                }
                Installed::Mirai(checkpoint, aliases) => {
                    let (_lease, selected) = self.selected_local_models(ProviderKind::Uzu).await?;
                    if selected.iter().any(|(model, _)| aliases.contains(model)) {
                        return Err("This model is selected by an agent or conversation. Select another model first.".into());
                    }
                    {
                        let _guard = self.uzu.guard_removal(&aliases).await?;
                        mirai::remove(&checkpoint).await?;
                    }
                    self.local_models.downloads.forget(&checkpoint.id());
                    self.mirai_menu(&current, &local::Destination::Library, true)
                        .await
                }
            };
        }
        let downloads = &self.local_models.downloads;
        if let Some(ticket) = args.strip_prefix("dismiss ") {
            downloads.dismiss_sidebar(ticket);
            return Ok(CommandResult::Events(Vec::new()));
        }
        if args == "marketplace" {
            return Ok(super::marketplace::home(&current));
        }
        if let Some(value) = args.strip_prefix("use mirai://") {
            return self
                .mirai_action(kit, current, "models", &format!("- use mirai://{value}"))
                .await;
        }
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
                    file: Installed::Gguf(file),
                    token,
                }));
                Ok(result)
            }
            "use" => {
                let kind = ProviderKind::LlamaCpp;
                let (dest, provider) = {
                    let state = self.state.lock().await;
                    match local::Destination::for_download(&state, &current, kind, "gguf", value)? {
                        local::DownloadTarget::Connections(view) => return Ok(view),
                        local::DownloadTarget::Agent(dest) => {
                            let provider = dest.check(&state, &current, kind)?;
                            (dest, provider)
                        }
                    }
                };
                self.use_installed(kit, current, &dest, (&provider, kind), value)
                    .await
            }
            _ => Err("Unknown download action".into()),
        }
    }

    pub(super) async fn confirm_mirai_removal(
        &self,
        current: &SessionConfig,
        entry: mirai::Entry,
    ) -> CommandResult {
        let token = uuid::Uuid::new_v4().to_string();
        let prompt = PanelSpec::new(
            "remove-mirai",
            "downloads",
            "Delete this model?",
            format!(
                "Remove {} ({}) from the Mirai cache on this machine?",
                entry.checkpoint.repo, entry.checkpoint.revision
            ),
        )
        .with_actions(vec![
            Choice::new("close", "Keep model"),
            Choice::new(format!("confirm-remove {token}"), "Delete from disk"),
        ])
        .with_dismiss("close");
        self.state.lock().await.pending = Some(PendingUi::RemoveModel(Removal {
            room: current.room.to_string(),
            agent: current.agent.to_string(),
            token,
            file: Installed::Mirai(entry.checkpoint, entry.aliases),
        }));
        panel(current, prompt)
    }

    // The lease stays with the caller through removal. The boolean identifies this
    // workspace, where a relative GGUF path can be resolved unambiguously.
    async fn selected_local_models(
        &self,
        kind: ProviderKind,
    ) -> Result<(crate::storage::FileLease, Vec<(String, bool)>), String> {
        let mut state = self.state.lock().await;
        let _lease = state.store.edit_lease()?;
        state.reload_agents()?;
        state.reload_providers()?;
        let local_providers: std::collections::BTreeSet<_> = state
            .store
            .providers()
            .profiles
            .values()
            .filter(|provider| provider.kind == kind)
            .map(|provider| provider.id.clone())
            .collect();
        let current = state.store.project_path().to_owned();
        let mut models: Vec<_> = state
            .store
            .agents()
            .into_iter()
            .filter(|(agent, _)| local_providers.contains(&agent.provider))
            .map(|(agent, _)| (agent.model, true))
            .collect();
        models.extend(
            state
                .runtime
                .running
                .iter()
                .filter_map(|((_, id), running)| {
                    state
                        .store
                        .agent(id)
                        .filter(|agent| local_providers.contains(&agent.provider))
                        .map(|_| (running.model.clone(), true))
                }),
        );
        drop(state);
        let others = crate::sync::blocking(|| {
            store::other_local_models(&self.state_dir.join("projects"), &current, &local_providers)
        })?;
        models.extend(others.into_iter().map(|model| (model, false)));
        Ok((_lease, models))
    }

    async fn remove_model(&self, cache: &Cache, file: &ModelFile) -> Result<(), String> {
        let (_lease, models) = self.selected_local_models(ProviderKind::LlamaCpp).await?;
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
            for (model, local) in models {
                if used(&model, local.then_some(self.workspace.as_path()))? {
                    return Err(selected.into());
                }
            }
            cache.remove(file)
        })
    }
}

pub(super) fn installed(current: &SessionConfig, cache: &Cache) -> CommandResult {
    let mut entries: Vec<_> = crate::sync::blocking(|| cache.models())
        .into_iter()
        .map(|file| {
            choice(
                format!("details {}", file.id()),
                &file.name,
                format!("{} · {}", file.repo, &file.revision[..12]),
            )
            .with_model_library(Entry::Item {
                name: crate::local_models::display_name(&file.id()).unwrap_or(file.name),
                detail: format!("{} · {}", file.repo, &file.revision[..12]),
                metric: String::new(),
                status: "Installed".into(),
            })
        })
        .collect();
    let title = if entries.is_empty() {
        "No installed GGUF models"
    } else {
        "Installed GGUF models"
    };
    entries.push(Choice::new("marketplace", "Model library").with_model_library(Entry::Back));
    choices(current, "downloads", title, entries)
}

pub(super) fn model_panel(file: &ModelFile, confirmation: Option<&str>) -> PanelSpec {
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
                Choice::new(format!("use {id}"), "Use model"),
                Choice::new(format!("remove {id}"), "Delete from disk…"),
                Choice::new("installed", "Installed GGUF models").with_model_library(Entry::Back),
            ],
        )
    };
    PanelSpec::new("installed-gguf", "downloads", title, body)
        .with_actions(actions)
        .with_dismiss("close")
}

pub(super) fn panel(current: &SessionConfig, panel: PanelSpec) -> CommandResult {
    CommandResult::Events(vec![Event::Panel {
        conversation: current.room.as_str().into(),
        panel,
    }])
}
