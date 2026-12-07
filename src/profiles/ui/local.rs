//! The GGUF picker for the current conversation, a new agent, or an agent being edited.
use super::*;
use crate::local_models::{
    cache::Cache,
    hub::{Hub, ModelFile, SearchScope},
};
use roomkit_tui::protocol::ModelLibraryEntry as Entry;

#[derive(Clone, Debug)]
pub(in crate::profiles) enum Destination {
    Library,
    Current,
    New(String),
    Edit(String),
}

pub(super) enum DownloadTarget {
    Agent(Destination),
    Connections(CommandResult),
}

impl SearchScope {
    /// The scope a search verb asks for.
    fn of(verb: &str) -> Option<Self> {
        match verb {
            "search" => Some(Self::LanguageModels),
            "all-search" | "background-search" => Some(Self::All),
            _ => None,
        }
    }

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

    fn generation_choice(&self) -> Choice {
        choice(
            self.arg("generation", ""),
            "GGUF generation settings",
            "Sampling and thinking settings for this agent and model",
        )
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

    /// Resolve a model chosen outside an agent form, including first-run setup.
    pub(super) fn for_download(
        state: &State,
        current: &SessionConfig,
        kind: ProviderKind,
        source: &str,
        model: &str,
    ) -> Result<DownloadTarget, String> {
        if !state.store.agents().is_empty() {
            return Ok(DownloadTarget::Agent(Self::Current));
        }
        let connections: Vec<_> = state
            .store
            .providers()
            .profiles
            .values()
            .filter(|p| p.kind == kind)
            .collect();
        match connections.as_slice() {
            [] => Err("Add a matching local connection in /providers to use this model.".into()),
            [only] => Ok(DownloadTarget::Agent(Self::New(only.id.clone()))),
            _ => Ok(DownloadTarget::Connections(choices(
                current,
                "providers",
                "Choose a connection for your first agent",
                connections
                    .iter()
                    .map(|p| {
                        choice(
                            Self::New(p.id.clone()).source_arg(source, "use", model),
                            &p.label,
                            "Create an agent with this model",
                        )
                    })
                    .collect(),
            ))),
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
            entries.push(self.generation_choice());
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

    /// Open a live search of the Hub, with `query` already typed.
    fn open_search(
        &self,
        current: &SessionConfig,
        scope: SearchScope,
        query: &str,
    ) -> CommandResult {
        let title = match scope {
            SearchScope::LanguageModels => "Search Hugging Face",
            SearchScope::All => "Search all GGUF models",
        };
        let search = SearchSpec::new(self.arg(scope.search_action(), ""), self.command(), title)
            .with_placeholder("Model name or owner/repository")
            .with_query(query);
        CommandResult::Events(vec![Event::Search {
            conversation: current.room.as_str().into(),
            search,
        }])
    }

    /// The repositories answering `query`: an exact `owner/repository` first,
    /// then the Hub's matches, most downloaded first.
    async fn results(
        &self,
        hub: &Hub,
        query: &str,
        scope: SearchScope,
    ) -> Result<Vec<Choice>, String> {
        let open = |repo: &str, metric: String, task: Option<&str>| {
            let purpose = match task {
                Some("text-generation") => "Generates text",
                Some("image-text-to-text") => "Answers questions about text and images",
                Some("automatic-speech-recognition") => "Transcribes speech",
                Some("text-to-speech") => "Reads text aloud",
                Some("feature-extraction") => "Creates embeddings for search",
                _ => "",
            };
            let option = choice(
                self.arg(scope.repo_action(), &format!("{repo} {query}")),
                repo,
                if purpose.is_empty() {
                    metric.clone()
                } else {
                    format!("{purpose} · {metric}")
                },
            );
            if matches!(self, Self::Library) {
                let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
                let detail = if purpose.is_empty() {
                    owner.into()
                } else {
                    format!("{purpose} · {owner}")
                };
                option.with_model_library(Entry::Item {
                    name: name.into(),
                    detail,
                    metric,
                    status: String::new(),
                })
            } else {
                option
            }
        };
        let exact = crate::local_models::hub::valid_repo(query);
        let mut entries = Vec::new();
        if exact {
            entries.push(open(query, "Open this repository".into(), None));
        }
        let found = match hub.search(query, scope).await {
            Ok(found) => found,
            Err(_) if exact => return Ok(entries),
            Err(error) => return Err(error),
        };
        for hit in found {
            let entry = open(
                &hit.id,
                downloads_label(hit.downloads),
                hit.pipeline_tag.as_deref(),
            );
            if exact && hit.id.eq_ignore_ascii_case(query) {
                entries[0] = entry;
            } else {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    async fn files(
        &self,
        current: &SessionConfig,
        hub: &Hub,
        (repo, query): (&str, &str),
        scope: SearchScope,
    ) -> Result<CommandResult, String> {
        let cache = Cache::locate()?;
        let variants = hub
            .variants(repo, None)
            .await
            .map_err(|e| format!("Could not list GGUF files in {repo}. {e}"))?;
        let variants = model_guide::gguf_choices(variants, hardware::device().memory_bytes());
        let mut entries = Vec::new();
        for (model, name, detail) in variants
            .into_iter()
            .filter(|(v, _, _)| v.first.id().len() <= 256)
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
            let file = &model.first;
            let size = model_guide::download_size(model.size);
            let option = choice(
                self.arg(action, &file.id()),
                &name,
                format!("{size} · {status} · {detail}"),
            );
            entries.push(if matches!(self, Self::Library) {
                option.with_model_library(Entry::Item {
                    name,
                    detail,
                    metric: size,
                    status: if installed { "Installed" } else { "Download" }.into(),
                })
            } else {
                option
            });
        }
        let title = if entries.is_empty() {
            format!("No installable GGUF files in {repo}")
        } else {
            format!(
                "{repo} · Sizes include all parts of each download. {}",
                model_guide::memory_guide()
            )
        };
        let back = choice(
            self.arg(scope.search_action(), query),
            "Back to search",
            "Choose another repository",
        );
        entries.push(if matches!(self, Self::Library) {
            back.with_model_library(Entry::Back)
        } else {
            back
        });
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
            if verb == "generation" {
                if self.resources.tasks.root_of(current.room.as_str()) != current.room.as_str() {
                    return Err("Return to the parent conversation before editing agents".into());
                }
                return generation::form(&mut state, &current, &dest);
            }
            if verb == "context" && matches!(dest, Destination::Current) {
                return self.local_context_form(&mut state, &current);
            }
            if let Some(scope) = SearchScope::of(verb) {
                return Ok(dest.open_search(&current, scope, value));
            }
            provider
        };
        // A repository chosen in a search carries the query to return to.
        let (repo, query) = value.split_once(' ').unwrap_or((value, ""));
        match verb {
            "repo" => {
                dest.files(
                    &current,
                    &Hub::public()?,
                    (repo, query),
                    SearchScope::LanguageModels,
                )
                .await
            }
            "all-repo" | "background-repo" => {
                dest.files(&current, &Hub::public()?, (repo, query), SearchScope::All)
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

/// The results of `query` for the search `args` names (`<target> <verb>`),
/// as the `name` command's destination sees them.
pub(super) async fn search(name: &str, args: &str, query: &str) -> Result<Vec<Choice>, String> {
    let mut words = args.splitn(2, ' ');
    let dest = Destination::parse(name, words.next().unwrap_or(""))?;
    let scope = SearchScope::of(words.next().unwrap_or("")).ok_or("Unknown model search")?;
    dest.results(&Hub::public()?, query.trim(), scope).await
}

/// A repository's downloads, compact: `950 downloads`, `12.3k downloads`.
fn downloads_label(downloads: u64) -> String {
    let count = match downloads {
        0..1_000 => downloads.to_string(),
        1_000..1_000_000 => format!("{:.1}k", downloads as f64 / 1e3),
        _ => format!("{:.1}M", downloads as f64 / 1e6),
    };
    format!(
        "{} downloads",
        count.replace(".0k", "k").replace(".0M", "M")
    )
}
