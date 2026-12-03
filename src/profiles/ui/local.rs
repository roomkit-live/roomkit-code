//! The GGUF picker for the current conversation, a new agent, or an agent being edited.
use super::*;
use crate::local_models::{
    cache::Cache,
    hub::{Hub, ModelFile, SearchScope},
};

#[derive(Clone, Debug)]
pub(in crate::profiles) enum Destination {
    Library,
    Current,
    New(String),
    Edit(String),
}

impl SearchScope {
    fn search_action(self) -> &'static str {
        match self {
            Self::LanguageModels => "search",
            Self::All => "all-search",
        }
    }
    fn repo_action(self) -> &'static str {
        match self {
            Self::LanguageModels => "repo",
            Self::All => "all-repo",
        }
    }
}

impl Destination {
    pub(super) fn command(&self) -> &'static str {
        match self {
            Self::Library => "models",
            Self::Current => "model",
            Self::New(_) => "providers",
            Self::Edit(_) => "agents",
        }
    }

    fn arg(&self, verb: &str, rest: &str) -> String {
        self.source_arg("gguf", verb, rest)
    }

    pub(super) fn source_arg(&self, source: &str, verb: &str, rest: &str) -> String {
        let target = match self {
            Self::Current | Self::Library => "-",
            Self::New(id) | Self::Edit(id) => id,
        };
        format!("{source} {target} {verb} {rest}")
            .trim_end()
            .to_owned()
    }

    pub(super) fn parse(command: &str, target: &str) -> Result<Self, String> {
        match command {
            "models" if target == "-" => Ok(Self::Library),
            "model" if target == "-" => Ok(Self::Current),
            "providers" if model::valid_id(target) => Ok(Self::New(target.into())),
            "agents" if model::valid_id(target) => Ok(Self::Edit(target.into())),
            _ => Err("Invalid local model destination".into()),
        }
    }

    pub(super) fn check(
        &self,
        state: &State,
        current: &SessionConfig,
        kind: ProviderKind,
    ) -> Result<String, String> {
        let id = match self {
            Self::Library => return Err("Choose an agent to use an installed model".into()),
            Self::New(id) => Some(id.clone()),
            Self::Edit(id) => state.store.agent(id).map(|a| a.provider),
            Self::Current => state
                .running_agent(current.room.as_str(), current.agent.as_str())
                .map(|a| a.provider),
        };
        if let Some(id) = id
            && state.store.provider(&id).is_some_and(|p| p.kind == kind)
        {
            return Ok(id);
        }
        Err(format!(
            "Choose an agent with a {} connection first",
            if kind == ProviderKind::Uzu {
                "Local Uzu"
            } else {
                "local llama.cpp"
            }
        ))
    }

    pub(in crate::profiles) fn menu(
        &self,
        current: &SessionConfig,
    ) -> Result<CommandResult, String> {
        let mut entries = vec![choice(
            self.arg("search", ""),
            "Search Hugging Face",
            "Language models for text or image-and-text input",
        )];
        entries.push(choice(
            self.arg("all-search", ""),
            "Search all GGUF models",
            "Include audio, other tasks and repositories without a task tag",
        ));
        if let Self::Library = self {
            return Ok(choices(
                current,
                self.command(),
                "Hugging Face · GGUF models",
                entries,
            ));
        }
        if let Self::Current = self {
            entries.push(choice(
                self.arg("context", ""),
                "Agent context capacity",
                "Set the token window for this agent’s local models",
            ));
        }
        for file in crate::sync::blocking(|| Cache::locate().map(|c| c.models()))? {
            entries.push(choice(
                self.arg("use", &file.id()),
                &file.name,
                format!("{} · {} · installed", file.repo, &file.revision[..12]),
            ));
        }
        if let Self::New(id) = self {
            entries.push(choice(
                Action::NewAgentOn {
                    provider: id,
                    model: "",
                    typed: true,
                }
                .to_string(),
                "Enter a GGUF path or model ID",
                "Use a local file or repository:quantization",
            ));
        }
        Ok(choices(
            current,
            self.command(),
            "Local GGUF models",
            entries,
        ))
    }

    pub(super) async fn search(
        &self,
        current: &SessionConfig,
        query: &str,
        scope: SearchScope,
    ) -> Result<CommandResult, String> {
        let hub = Hub::public()?;
        if crate::local_models::hub::valid_repo(query) {
            return self.files(current, &hub, query, scope).await;
        }
        let repos = hub.search(query, scope).await?;
        let mut entries: Vec<_> = repos
            .into_iter()
            .map(|r| choice(self.arg(scope.repo_action(), &r), r, "Choose a GGUF file"))
            .collect();
        let title = if entries.is_empty() {
            "No matching GGUF repositories"
        } else {
            "Choose a Hugging Face repository"
        };
        entries.push(choice(
            self.arg(scope.search_action(), ""),
            "Search again",
            "Enter a model name or owner/repository",
        ));
        Ok(choices(current, self.command(), title, entries))
    }

    async fn files(
        &self,
        current: &SessionConfig,
        hub: &Hub,
        repo: &str,
        scope: SearchScope,
    ) -> Result<CommandResult, String> {
        let cache = Cache::locate()?;
        let variants = hub
            .variants(repo, None)
            .await
            .map_err(|e| format!("Could not list GGUF files in {repo}. {e}"))?;
        let mut entries = Vec::new();
        for model in variants
            .into_iter()
            .filter(|v| v.first.id().len() <= 256)
            .take(1000)
        {
            let installed = cache.installed(&model.first);
            let status = if installed {
                "installed"
            } else {
                "download in background"
            };
            let action = match (self, installed) {
                (Self::Library, true) => "details",
                (Self::Library, false) => "download",
                _ => "use",
            };
            entries.push(choice(
                self.arg(action, &model.first.id()),
                model.first.name,
                format!("{:.2} GB · {status}", model.size as f64 / 1e9),
            ));
        }
        let title = if entries.is_empty() {
            format!("No installable GGUF files in {repo}")
        } else {
            format!("Choose a GGUF file · {repo}")
        };
        entries.push(choice(
            self.arg(scope.search_action(), ""),
            "Search again",
            "Choose another repository",
        ));
        Ok(choices(current, self.command(), &title, entries))
    }
}

impl Profiles {
    pub(super) async fn local_action(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        command: &str,
        args: &str,
    ) -> Result<CommandResult, String> {
        let mut words = args.splitn(3, ' ');
        let dest = Destination::parse(command, words.next().unwrap_or(""))?;
        let verb = words.next().unwrap_or("");
        let value = words.next().unwrap_or("");
        let provider = {
            let mut state = self.state.lock().await;
            let provider = if matches!(dest, Destination::Library) {
                None
            } else {
                Some(dest.check(&state, &current, ProviderKind::LlamaCpp)?)
            };
            state.pending = None;
            if verb == "context" && matches!(dest, Destination::Current) {
                return self.local_context_form(&mut state, &current);
            }
            if matches!(verb, "search" | "all-search" | "background-search") {
                let scope = if verb == "search" {
                    SearchScope::LanguageModels
                } else {
                    SearchScope::All
                };
                let form = FormSpec::new(
                    uuid::Uuid::new_v4().to_string(),
                    dest.command(),
                    "Search Hugging Face",
                    vec![field(
                        "query",
                        "Model or repository",
                        "",
                        "Leave empty for popular GGUF models",
                        false,
                        FieldKind::Text,
                    )],
                );
                return Ok(open_form(
                    &mut state,
                    &current,
                    form,
                    Target::Hub(dest, scope),
                ));
            }
            provider
        };
        match verb {
            "repo" => {
                dest.files(
                    &current,
                    &Hub::public()?,
                    value,
                    SearchScope::LanguageModels,
                )
                .await
            }
            "all-repo" | "background-repo" => {
                dest.files(&current, &Hub::public()?, value, SearchScope::All)
                    .await
            }
            "details" if matches!(dest, Destination::Library) => {
                let file = selection(value)?;
                if !Cache::locate()?.installed(&file) {
                    return Err("This GGUF is no longer installed. Refresh /models.".into());
                }
                Ok(downloads::panel(
                    &current,
                    downloads::model_panel(&file, None),
                ))
            }
            "download" => self.download_local(&current, selection(value)?, Cache::locate()?),
            "use" => {
                self.select_local(
                    kit,
                    current,
                    dest,
                    provider.as_deref().ok_or("Choose a local agent first")?,
                    value,
                )
                .await
            }
            _ => Err("Unknown GGUF selection".into()),
        }
    }

    fn download_local(
        &self,
        current: &SessionConfig,
        file: ModelFile,
        cache: Cache,
    ) -> Result<CommandResult, String> {
        let downloads = &self.local_models.downloads;
        if !cache.installed(&file) {
            downloads.start(cache, file)?;
        }
        Ok(CommandResult::Events(vec![Event::Panel {
            conversation: current.room.as_str().into(),
            panel: downloads.panel(),
        }]))
    }

    async fn select_local(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        dest: Destination,
        provider: &str,
        id: &str,
    ) -> Result<CommandResult, String> {
        let file = selection(id)?;
        let cache = Cache::locate()?;
        if !cache.installed(&file) {
            return self.download_local(&current, file, cache);
        }
        self.use_installed(kit, current, &dest, (provider, ProviderKind::LlamaCpp), id)
            .await
    }

    pub(super) async fn use_installed(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        dest: &Destination,
        (provider, kind): (&str, ProviderKind),
        id: &str,
    ) -> Result<CommandResult, String> {
        if self.resources.compactions.turning(current.room.as_str()) {
            return Err("Wait for the current turn to finish before switching models".into());
        }
        let mut state = self.state.lock().await;
        let _lease = matches!(dest, Destination::Current)
            .then(|| state.store.edit_lease())
            .transpose()?;
        state.reload_providers()?;
        state.reload_agents()?;
        if dest.check(&state, &current, kind)? != provider {
            return Err("The agent connection changed. Choose the model again.".into());
        }
        match dest {
            Destination::Library => Err("Choose an agent to use a model".into()),
            Destination::Current => {
                self.change_current(kit, &mut state, current, |state, agent| {
                    self.switch(state, agent, id)
                })
                .await
            }
            Destination::New(provider) => {
                new_agent_form(
                    &self.uzu,
                    &mut state,
                    &current,
                    (provider, id, self.reported(provider, id)),
                    false,
                )
                .await
            }
            Destination::Edit(agent) => {
                let mut profile = state.store.agent(agent).ok_or("Unknown agent")?;
                self.switch(&state, &mut profile, id);
                edit_agent_form(&self.uzu, &mut state, &current, Some(&profile)).await
            }
        }
    }
}

fn selection(id: &str) -> Result<ModelFile, String> {
    if id.len() > 256 {
        return Err("Model identifier is too long".into());
    }
    ModelFile::parse(id).ok_or_else(|| "Invalid GGUF selection".into())
}
