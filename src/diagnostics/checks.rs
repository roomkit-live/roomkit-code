//! Local probes run only when the user requests a check.
use super::*;
use roomkit_tui::protocol::{PanelDetail, PanelSection, SidebarTone as Tone};

impl Diagnostics {
    pub(crate) async fn checks(
        &self,
        current: &SessionConfig,
        kit: &RoomKit<SqliteStore>,
        workspace: &Path,
        profiles: &crate::profiles::Profiles,
    ) -> CommandResult {
        let workspace_check = crate::sync::blocking(|| {
            std::fs::read_dir(workspace)
                .and_then(|mut dir| dir.next().transpose())
                .is_ok()
        });
        let workspace = if workspace_check {
            PanelSection::from_details(
                "Workspace is readable",
                vec![PanelDetail::new("Directory", workspace.display().to_string()).mono()],
            )
            .with_tone(Tone::Success)
        } else {
            PanelSection::new(
                "Workspace cannot be read",
                format!(
                    "Check that this directory exists and RoomKit can read it.\n{}",
                    workspace.display()
                ),
            )
            .with_tone(Tone::Error)
        };
        let readable = matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                kit.get_room(
                    &current.room,
                    roomkit::GetRoomOptions {
                        organization_id: current.organization.clone(),
                    }
                )
            )
            .await,
            Ok(Ok(_))
        );
        let database = if readable {
            PanelSection::new(
                "Conversation database is readable",
                "RoomKit retrieved this conversation from its store.",
            )
            .with_tone(Tone::Success)
        } else {
            PanelSection::new("Conversation read failed","The store could not return this conversation within three seconds. Check the state directory and open Application activity for related errors.").with_tone(Tone::Error)
        };
        let writable = crate::sync::blocking(|| {
            self.path.parent().is_some_and(|dir| {
                tempfile::tempfile_in(dir)
                    .and_then(|mut file| {
                        file.write_all(b"RoomKit diagnostic check")?;
                        file.sync_data()
                    })
                    .is_ok()
            })
        });
        let storage = if writable {
            PanelSection::new(
                "Diagnostic directory is writable",
                "A temporary file was written and flushed in the diagnostic directory.",
            )
            .with_tone(Tone::Success)
        } else {
            PanelSection::new("Diagnostic directory write failed","Check available disk space and write access to the directory containing the diagnostic log.").with_tone(Tone::Error)
        };
        report::render(
            current,
            "Run local checks",
            vec![
                workspace,
                database,
                storage,
                profiles.check_connection(current).await,
            ],
        )
    }
}
