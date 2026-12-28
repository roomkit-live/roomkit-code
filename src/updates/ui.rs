use super::*;
use roomkit_tui::protocol::{
    Choice, Event, PanelSpec, SidebarAction, SidebarContent, SidebarEntry, SidebarSection,
    SidebarTone,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};

fn panel(body: String) -> PanelSpec {
    PanelSpec::new(
        uuid::Uuid::new_v4().to_string(),
        "update",
        "RoomKit Code · updates",
        body,
    )
    .with_dismiss("dismiss")
}
impl Updates {
    pub fn events(&self, view: &SessionConfig) -> Vec<Event> {
        let label = self.label();
        // A view without the command, as when setting up, shows the version alone.
        let offered = view.commands.iter().any(|command| command.name == "update");
        let text = if offered {
            label
        } else {
            label.trim_end_matches(" · /update").to_owned()
        };
        let mut events = vec![Event::ApplicationInfo {
            conversation: view.room.as_str().into(),
            text: Some(text),
        }];
        if let Some((room, panel)) = &self.state().panel
            && room == view.room.as_str()
        {
            events.push(Event::PanelUpdated {
                conversation: room.as_str().into(),
                panel: panel.clone(),
            });
        }
        events
    }
    pub fn sidebar(&self, gui: bool) -> SidebarSection {
        let action = SidebarAction::new("update", "");
        if gui {
            return SidebarSection::new(
                self.label().trim_end_matches(" · /update"),
                SidebarContent::Entries {
                    entries: Vec::new(),
                },
            )
            .with_action(action);
        }
        SidebarSection::new(
            "Application",
            SidebarContent::Entries {
                entries: vec![
                    SidebarEntry::new(self.label())
                        .with_tone(SidebarTone::Muted)
                        .with_action(action),
                ],
            },
        )
    }
    fn finish(&self, room: &str, mut panel: PanelSpec, result: Result<Option<Action>>) {
        match result {
            Ok(Some(action)) => {
                let token = uuid::Uuid::new_v4().to_string();
                let label = match &action {
                    Action::Install(r) => format!("Install {}", r.tag_name),
                    Action::Rollback(v) => format!("Restore v{v}"),
                };
                panel.actions = vec![
                    Choice::new(format!("confirm {token}"), label).with_description(
                        "Takes effect on next launch; current conversation continues",
                    ),
                ];
                self.state().pending = Some((room.into(), token, action));
            }
            Ok(None) => {}
            Err(e) => {
                self.record_failure(e.as_ref());
                panel.body = format!(
                    "Could not complete this operation.\n\n{e}\n\nYour current installation remains available. Use /update to try again."
                );
            }
        }
        self.state().panel = Some((room.into(), panel));
        self.changes.send_replace(());
    }
    pub fn handle(
        self: &Arc<Self>,
        view: &SessionConfig,
        argument: &str,
    ) -> std::result::Result<CommandResult, String> {
        let room = view.room.to_string();
        if argument == "dismiss" {
            let mut state = self.state();
            if state.pending.as_ref().is_some_and(|p| p.0 == room) {
                state.pending = None;
            }
            state.panel = None;
            return Ok(CommandResult::Events(vec![]));
        }
        let Some(installation) = self.installation.clone() else {
            return Ok(CommandResult::Events(vec![Event::Panel {
                conversation: room.as_str().into(),
                panel: panel(self.managed_elsewhere()),
            }]));
        };
        crate::sync::blocking(|| installation.ensure_current(&self.exe))
            .map_err(|e| e.to_string())?;
        let guard =
            self.busy.clone().try_lock_owned().map_err(
                |_| "An update check or installation is already running; try again shortly",
            )?;
        let action = if let Some(token) = argument.strip_prefix("confirm ") {
            let mut state = self.state();
            if !state
                .pending
                .as_ref()
                .is_some_and(|p| p.0 == room && p.1 == token)
            {
                return Err("This update confirmation expired; open /update again".into());
            }
            state.pending.take().map(|p| p.2)
        } else {
            if !matches!(argument, "" | "check" | "rollback") {
                return Err("Use /update or /update rollback".into());
            }
            self.state().pending = None;
            None
        };
        let mut opening = panel(
            if action.is_some() {
                "Installing the selected version…"
            } else if argument == "rollback" {
                "Inspecting the previous version…"
            } else {
                "Checking for updates…"
            }
            .into(),
        );
        self.state().panel = Some((room.clone(), opening.clone()));
        let this = self.clone();
        let rollback = argument == "rollback";
        let response = CommandResult::Events(vec![Event::Panel {
            conversation: room.as_str().into(),
            panel: opening.clone(),
        }]);
        self.spawn(async move {
            let _guard = guard;
            if this.stop.is_cancelled() {
                return;
            }
            let result = this.run(installation, action, rollback, &mut opening).await;
            if !this.stop.is_cancelled() {
                this.finish(&room, opening, result);
            }
        });
        Ok(response)
    }

    /// How to update a program that this one does not replace itself.
    pub(super) fn managed_elsewhere(&self) -> String {
        if !self.application {
            return format!(
                "Version {CURRENT}\n\nUpdates are managed by the method you used to install RoomKit Code."
            );
        }
        let newer = match &self.state().release {
            Some(release) if version(release.number()).ok() > version(CURRENT).ok() => {
                format!("\nAvailable: {}", release.tag_name)
            }
            _ => String::new(),
        };
        format!(
            "Version {CURRENT}{newer}\n\nTo update, download the disk image, quit RoomKit Code and drag the new version to your Applications folder. Your conversations and settings stay.\n\n{LATEST}"
        )
    }

    async fn run(
        &self,
        installation: Installation,
        action: Option<Action>,
        rollback: bool,
        panel: &mut PanelSpec,
    ) -> Result<Option<Action>> {
        match action {
            Some(Action::Install(release)) => {
                let download = async { GitHub::new().await?.download(&release).await };
                let Some(downloaded) = self.stop.run_until_cancelled(download).await else {
                    return Ok(None);
                };
                let (file, checksum) = downloaded?;
                // Closing cancels the network request and waits for a commit already started.
                installation
                    .activate_download(self.exe.clone(), &release, file, checksum)
                    .await?;
                panel.body = format!(
                    "{} is installed.\n\nYour conversation continues with v{CURRENT}. Exit and launch RoomKit Code again to use the new version.\n\nThe previous binary is retained; /update rollback restores it after restarting. Application data is unchanged.",
                    release.tag_name
                );
                self.state().notice =
                    Some(format!("{} installed · restart to use", release.tag_name));
                Ok(None)
            }
            Some(Action::Rollback(previous)) => {
                let exe = self.exe.clone();
                let previous = blocking(move || {
                    installation.rollback(&exe, &previous)?;
                    Ok(previous)
                })
                .await?;
                panel.body = format!(
                    "v{previous} restored. Exit and launch RoomKit Code again to use it.\n\nApplication data is unchanged. Rollback restores the binary; it does not downgrade a future incompatible database format."
                );
                self.state().notice = Some(format!("v{previous} restored · restart to use"));
                Ok(None)
            }
            None if rollback => {
                let previous = blocking(move || installation.previous()).await?;
                panel.body = format!(
                    "Current: v{CURRENT}\nPrevious: v{previous}\n\nRestore the previous binary? Your current conversation will continue; restart afterward.\n\nApplication data is preserved. Binary rollback cannot undo incompatible data migrations introduced by future releases."
                );
                Ok(Some(Action::Rollback(previous)))
            }
            None => {
                let check = async { GitHub::new().await?.latest().await };
                let Some(checked) = self.stop.run_until_cancelled(check).await else {
                    return Ok(None);
                };
                let release = checked?;
                self.save_cache(release.clone()).await;
                self.state().release = release.clone();
                let Some(release) = release else {
                    panel.body = NO_UPDATE.into();
                    return Ok(None);
                };
                if version(release.number())? <= version(CURRENT)? {
                    panel.body = NO_UPDATE.into();
                    Ok(None)
                } else {
                    panel.body = format!(
                        "Current: v{CURRENT}\nAvailable: {}\nPlatform: {TARGET}\nDownload: {} bytes\nDestination: {}\n\nThe binary will be verified with the release's signed SHA-256 checksum.\nYour conversation will continue; the new version takes effect on next launch.\n\nRelease notes: https://github.com/roomkit-live/roomkit-code/releases/tag/{}",
                        release.tag_name,
                        release.asset(false)?.size,
                        installation.bin.display(),
                        release.tag_name
                    );
                    Ok(Some(Action::Install(release)))
                }
            }
        }
    }
}
