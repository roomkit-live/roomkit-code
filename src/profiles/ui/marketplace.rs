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
            "Find a model, then compare versions by download size and precision.",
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
            platform.as_ref().err().map_or(
                "Find local Uzu models for chat, screenshots and tools.",
                String::as_str,
            ),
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
            "No installed Mirai models".to_owned()
        } else if installed {
            "Installed Mirai models".to_owned()
        } else {
            format!(
                "Mirai catalogue · Choose by what you want to do. Within a model family, smaller editions save memory. {}",
                model_guide::memory_guide()
            )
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
        Ok(choices(current, dest.command(), &title, entries))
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
    let size = model_guide::download_size(entry.bytes);
    let detail = checkpoint_guide(entry);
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

fn checkpoint_guide(entry: &mirai::Entry) -> String {
    let usage = entry.capabilities.description();
    let mut detail = match model_guide::mirai_edition(entry.quantization.as_deref()) {
        Some(edition) => format!("{edition} · {usage}"),
        None => usage,
    };
    if model_guide::exceeds_memory(entry.bytes, hardware::device().memory_bytes()) {
        detail.push_str(" The download alone is at least as large as this computer’s memory.");
    }
    detail
}

fn checkpoint_panel(entry: &mirai::Entry, dest: &Destination, id: &str) -> PanelSpec {
    let (action, label) = if entry.installed {
        ("use", "Use model")
    } else {
        ("download", "Download in background")
    };
    let mut body = format!(
        "{}\n\n{}\n\nDownload size: {}. {}",
        entry.checkpoint.repo,
        checkpoint_guide(entry),
        model_guide::download_size(entry.bytes),
        model_guide::memory_guide(),
    );
    if let Some(tokens) = entry.capabilities.context_window.filter(|&n| n > 0) {
        body.push_str(&format!(
            "\nModel context limit: {tokens} tokens. Longer conversations use more memory."
        ));
    }
    body.push_str(&format!("\nRevision: {}", entry.checkpoint.revision));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirai_explains_registry_editions_and_supported_uses_before_downloading() {
        let mut entry = mirai::Entry {
            checkpoint: Checkpoint {
                repo: "example/Model-M".into(),
                revision: "rev1".into(),
            },
            bytes: 6_000_000_000,
            installed: false,
            aliases: vec![],
            quantization: Some("mirai-m".into()),
            capabilities: vec!["requires_tools".into(), "vision".into()].into(),
        };
        entry.capabilities.context_window = Some(65536);
        let dest = Destination::Library;
        let id = entry.checkpoint.id();
        let option = checkpoint_choice(&entry, &dest, &id, false);
        assert!(
            matches!(option.model_library.as_deref(), Some(Entry::Item { detail, metric, .. })
            if detail.contains("Medium edition") && detail.contains("Needs an enabled tool") && detail.contains("screenshots") && metric == "6.00 GB")
        );
        let panel = checkpoint_panel(&entry, &dest, &id);
        assert!(panel.body.contains("65536 tokens") && panel.actions[0].value.contains("download"));
        entry.quantization = None;
        entry.capabilities = vec![].into();
        entry.bytes = 0;
        let panel = checkpoint_panel(&entry, &dest, &id);
        assert!(panel.body.contains("Chat about text") && panel.body.contains("Size unknown"));
        assert!(
            !panel.body.contains("edition")
                && !panel.body.contains("screenshots")
                && !panel.body.contains("tokens")
        );
    }
}
