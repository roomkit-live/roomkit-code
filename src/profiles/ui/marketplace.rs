//! Browse and install models independently of the conversation's provider.
use super::{local::Destination, *};
use crate::local_models::{
    cache::Cache,
    mirai::{self, Checkpoint},
};
use roomkit_tui::protocol::PanelSpec;

pub(super) fn home(current: &SessionConfig) -> CommandResult {
    let mut entries = vec![choice(
        "huggingface",
        "Browse Hugging Face",
        "Search repositories and choose GGUF files",
    )];
    let mirai_help = crate::providers::uzu::check_platform();
    entries.push(choice(
        "mirai-catalog",
        "Browse Mirai",
        mirai_help
            .as_ref()
            .err()
            .map_or("Chat checkpoints for Uzu", String::as_str),
    ));
    entries.push(choice(
        "installed-hf",
        "Installed · Hugging Face",
        "Manage local GGUF files",
    ));
    if mirai_help.is_ok() {
        entries.push(choice(
            "installed-mirai",
            "Installed · Mirai",
            "Manage local Uzu checkpoints",
        ));
    }
    entries.push(choice(
        "transfers",
        "Downloads",
        "Progress and recent transfers from both catalogues",
    ));
    choices(current, "models", "Model library", entries)
}

impl Profiles {
    pub(super) async fn marketplace(
        &self,
        current: SessionConfig,
        args: &str,
    ) -> Result<CommandResult, String> {
        match args {
            "" => Ok(home(&current)),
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
            let action = if downloading {
                "transfers"
            } else if entry.installed && !matches!(dest, Destination::Library) {
                "use"
            } else {
                "details"
            };
            let state = if downloading {
                "downloading"
            } else if entry.installed {
                "installed"
            } else {
                "download"
            };
            entries.push(choice(
                dest.source_arg("mirai", action, &id),
                entry.checkpoint.repo,
                format!(
                    "{:.2} GB · {state} · {}",
                    entry.bytes as f64 / 1e9,
                    entry.capabilities.description()
                ),
            ));
        }
        let title = if installed && entries.is_empty() {
            "No installed Mirai models"
        } else if installed {
            "Installed Mirai models"
        } else {
            "Mirai catalogue"
        };
        if installed {
            entries.push(choice(
                dest.source_arg("mirai", "browse", ""),
                "Browse Mirai",
                "Choose a checkpoint to download",
            ));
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
            let (action, label) = if entry.installed {
                ("use", "Use in this conversation")
            } else {
                ("download", "Download in background")
            };
            let body = format!(
                "{}\n{} · {:.2} GB · {}",
                checkpoint.repo,
                checkpoint.revision,
                entry.bytes as f64 / 1e9,
                entry.capabilities.description()
            );
            let mut actions = vec![Choice::new(dest.source_arg("mirai", action, &id), label)];
            if entry.installed && matches!(dest, Destination::Library) {
                actions.push(Choice::new(
                    dest.source_arg("mirai", "remove", &id),
                    "Delete from disk…",
                ));
            }
            let panel = PanelSpec::new(
                "mirai-checkpoint",
                command,
                if entry.installed {
                    "Installed Mirai model"
                } else {
                    "Mirai model"
                },
                body,
            )
            .with_actions(actions);
            return Ok(downloads::panel(&current, panel));
        }
        if verb == "remove" && entry.installed && matches!(dest, Destination::Library) {
            return Ok(self.confirm_mirai_removal(&current, entry).await);
        }
        if verb != "use" || !entry.installed {
            return Err("Install this Mirai checkpoint in /models first".into());
        }
        let dest = if matches!(dest, Destination::Library) {
            Destination::Current
        } else {
            dest
        };
        let provider = dest.check(&*self.state.lock().await, &current, ProviderKind::Uzu)?;
        self.uzu.remember(&checkpoint.repo, &entry.capabilities);
        if let Some(capacity) = entry.context_window {
            crate::sync::lock(&self.reported)
                .insert((provider.clone(), checkpoint.repo.clone()), capacity);
        }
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
