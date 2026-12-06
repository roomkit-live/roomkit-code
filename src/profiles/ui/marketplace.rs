//! Browse and install models independently of the conversation's provider.
use super::{local::Destination, *};
use crate::local_models::{
    cache::Cache,
    mirai::{self, Checkpoint},
};
use roomkit_tui::protocol::{ModelLibraryEntry as Entry, PanelSpec};

pub(super) fn home(current: &SessionConfig) -> CommandResult {
    let platform = crate::providers::uzu::check_platform();
    let mut entries = vec![
        choice(
            "gguf - search",
            "Browse Hugging Face",
            "Find language models and choose a GGUF variant.",
        )
        .with_provider_brand("huggingface")
        .with_model_library(Entry::Source {
            name: "Hugging Face".into(),
            runtime: "GGUF · llama.cpp".into(),
            available: true,
        }),
        choice(
            "mirai-catalog",
            "Browse Mirai",
            platform
                .as_ref()
                .err()
                .map_or("Explore checkpoints for Apple silicon.", String::as_str),
        )
        .with_provider_brand("uzu")
        .with_model_library(Entry::Source {
            name: "Mirai".into(),
            runtime: "Uzu".into(),
            available: platform.is_ok(),
        }),
        choice(
            "installed-hf",
            "Installed · Hugging Face",
            "Manage local GGUF files",
        )
        .with_provider_brand("huggingface")
        .with_model_library(Entry::Installed),
        choice(
            "gguf - all-search",
            "Search all GGUF models",
            "Include audio and other model tasks",
        )
        .with_provider_brand("huggingface")
        .with_model_library(Entry::SearchAll),
    ];
    if platform.is_ok() {
        entries.push(
            choice(
                "installed-mirai",
                "Installed · Mirai",
                "Manage local Uzu checkpoints",
            )
            .with_provider_brand("uzu")
            .with_model_library(Entry::Installed),
        );
    }
    entries.push(
        choice(
            "transfers",
            "Downloads",
            "Progress and recent transfers from both catalogues",
        )
        .with_model_library(Entry::Transfers),
    );
    choices(
        current,
        "models",
        "Model library · Browse and download local models",
        entries,
    )
}

impl Profiles {
    pub(super) async fn marketplace(
        &self,
        current: SessionConfig,
        args: &str,
    ) -> Result<CommandResult, String> {
        match args {
            "" | "library" => Ok(home(&current)),
            "huggingface" => Destination::Library.menu(&current),
            "mirai-catalog" | "installed-mirai" => {
                self.mirai_menu(&current, &Destination::Library, args == "installed-mirai")
                    .await
            }
            "installed-hf" => Ok(downloads::installed(&current, &Cache::locate()?)),
            "transfers" => Ok(downloads::panel(
                &current,
                self.local_models.downloads.panel(),
            )),
            _ => Err("Unknown model library action".into()),
        }
    }

    pub(in crate::profiles) async fn mirai_menu(
        &self,
        current: &SessionConfig,
        dest: &Destination,
        installed: bool,
    ) -> Result<CommandResult, String> {
        let models = mirai::models().await?;
        let mut entries = Vec::new();
        for entry in models
            .into_iter()
            .filter(|entry| !installed || entry.installed)
        {
            let id = entry.checkpoint.id();
            let downloading = self.local_models.downloads.is_active(&id);
            entries.push(checkpoint_choice(&entry, dest, &id, downloading));
        }
        let title = if installed && entries.is_empty() {
            "No installed Mirai models"
        } else if installed {
            "Installed Mirai models"
        } else {
            "Mirai catalogue"
        };
        if installed {
            let browse = choice(
                dest.source_arg("mirai", "browse", ""),
                "Browse Mirai",
                "Choose a checkpoint to download",
            );
            entries.push(if matches!(dest, Destination::Library) {
                browse.with_model_library(Entry::Browse)
            } else {
                browse
            });
        }
        if matches!(dest, Destination::Library) {
            entries.push(Choice::new("library", "Model library").with_model_library(Entry::Back));
        }
        Ok(choices(current, dest.command(), title, entries))
    }

    pub(super) async fn mirai_action(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        command: &str,
        args: &str,
    ) -> Result<CommandResult, String> {
        let mut words = args.splitn(3, ' ');
        let dest = Destination::parse(command, words.next().unwrap_or(""))?;
        let verb = words.next().unwrap_or("");
        if verb == "transfers" {
            return Ok(downloads::panel(
                &current,
                self.local_models.downloads.panel(),
            ));
        }
        if verb == "browse" {
            return self.mirai_menu(&current, &dest, false).await;
        }
        let checkpoint = words
            .next()
            .and_then(Checkpoint::parse)
            .ok_or("Invalid Mirai checkpoint")?;
        let id = checkpoint.id();
        if verb == "download" {
            self.local_models.downloads.start_mirai(checkpoint)?;
            return Ok(downloads::panel(
                &current,
                self.local_models.downloads.panel(),
            ));
        }
        let entry = mirai::models()
            .await?
            .into_iter()
            .find(|m| m.checkpoint.id() == id)
            .ok_or("The checkpoint has changed. Refresh /models.")?;
        if verb == "details" {
            let panel = checkpoint_panel(&entry, &dest, &id);
            return Ok(downloads::panel(&current, panel));
        }
        if verb == "remove" && entry.installed && matches!(dest, Destination::Library) {
            return Ok(self.confirm_mirai_removal(&current, entry).await);
        }
        if verb != "use" || !entry.installed {
            return Err("Install this Mirai checkpoint in /models first".into());
        }
        let dest = if matches!(dest, Destination::Library) {
            let state = self.state.lock().await;
            match Destination::for_download(&state, &current, ProviderKind::Uzu, "mirai", &id)? {
                local::DownloadTarget::Agent(dest) => dest,
                local::DownloadTarget::Connections(view) => return Ok(view),
            }
        } else {
            dest
        };
        let provider = dest.check(&*self.state.lock().await, &current, ProviderKind::Uzu)?;
        self.remember_mirai(&provider, &entry);
        self.use_installed(
            kit,
            current,
            &dest,
            (&provider, ProviderKind::Uzu),
            &checkpoint.repo,
        )
        .await
    }
}

fn checkpoint_choice(
    entry: &mirai::Entry,
    dest: &Destination,
    id: &str,
    downloading: bool,
) -> Choice {
    let (verb, state) = match (downloading, entry.installed, dest) {
        (true, _, _) => ("transfers", "Downloading"),
        (false, true, Destination::Library) => ("details", "Installed"),
        (false, true, _) => ("use", "Installed"),
        (false, false, _) => ("details", "Available"),
    };
    let size = format!("{:.2} GB", entry.bytes as f64 / 1e9);
    let detail = entry.capabilities.description();
    let repo = &entry.checkpoint.repo;
    let option = choice(
        dest.source_arg("mirai", verb, id),
        repo,
        format!("{size} · {state} · {detail}"),
    );
    if matches!(dest, Destination::Library) {
        option.with_model_library(Entry::Item {
            name: repo.rsplit('/').next().unwrap_or(repo).into(),
            detail,
            metric: size,
            status: state.into(),
        })
    } else {
        option
    }
}

fn checkpoint_panel(entry: &mirai::Entry, dest: &Destination, id: &str) -> PanelSpec {
    let (action, label) = if entry.installed {
        ("use", "Use model")
    } else {
        ("download", "Download in background")
    };
    let body = format!(
        "{}\n{} · {:.2} GB · {}",
        entry.checkpoint.repo,
        entry.checkpoint.revision,
        entry.bytes as f64 / 1e9,
        entry.capabilities.description()
    );
    let mut actions = vec![Choice::new(dest.source_arg("mirai", action, id), label)];
    if entry.installed && matches!(dest, Destination::Library) {
        actions.push(Choice::new(
            dest.source_arg("mirai", "remove", id),
            "Delete from disk…",
        ));
    }
    if matches!(dest, Destination::Library) {
        actions.push(
            Choice::new(dest.source_arg("mirai", "browse", ""), "Mirai catalogue")
                .with_model_library(Entry::Back),
        );
    }
    PanelSpec::new(
        "mirai-checkpoint",
        dest.command(),
        if entry.installed {
            "Installed Mirai model"
        } else {
            "Mirai model"
        },
        body,
    )
    .with_actions(actions)
}
