//! The host-selected desktop and the setup errors RoomKit Code can act on.
use std::{io::ErrorKind, path::Path};

use roomkit_tools_computer_use::{
    ComputerBackend, ComputerFuture, ComputerInspectWindowInput, ComputerInspectWindowResult,
    ComputerListWindowsInput, ComputerListWindowsResult, CuaDriver,
};
use roomkit_tools_core::ToolError;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(crate) struct DesktopDriver {
    driver: CuaDriver,
    launcher: String,
}

impl DesktopDriver {
    pub(crate) fn new(command: String, args: Vec<String>) -> Self {
        let launcher = Path::new(&command)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.len() <= 100 && !name.chars().any(char::is_control))
            .unwrap_or("[computer].command")
            .to_owned();
        Self {
            driver: CuaDriver::new(command, args),
            launcher,
        }
    }

    /// Use the same MCP request as the agent. Discard the window titles locally.
    pub(crate) async fn check(&self) -> crate::Result<()> {
        self.list_windows(ComputerListWindowsInput {}, &CancellationToken::new())
            .await?;
        Ok(())
    }

    fn explain(&self, error: ToolError) -> ToolError {
        let ToolError::Io { operation, source } = error else {
            return error;
        };
        let launcher = &self.launcher;
        let message = match source.kind() {
            ErrorKind::NotFound => format!(
                "Cua Driver could not start because launcher '{launcher}' or its interpreter was not found. \
                 Install the launcher on the host or set [computer].command to its executable path. \
                 For a Cua Space, start RoomKit Code with --config <file> pointing to the Space's launcher."
            ),
            ErrorKind::PermissionDenied => format!(
                "The host denied permission to execute Cua launcher '{launcher}'. \
                 Check its executable permissions and the path in [computer].command."
            ),
            _ => format!(
                "Unable to {operation} using launcher '{launcher}'. \
                 Check [computer].command and args in the file passed to --config. \
                 Verify the launcher serves Cua Driver over MCP stdio on the intended desktop. \
                 For a Space, check that it is running and reachable."
            ),
        };
        // The RoomKit adapter shares this message with the model and tool card.
        // Raw transport errors, host paths and launcher arguments stay private.
        ToolError::UnsupportedResource(format!(
            "{message} Test the connection with roomkit-code --check-computer using the same configuration."
        ))
    }
}

impl ComputerBackend for DesktopDriver {
    fn list_windows<'a>(
        &'a self,
        input: ComputerListWindowsInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerListWindowsResult> {
        Box::pin(async move {
            self.driver
                .list_windows(input, cancel)
                .await
                .map_err(|e| self.explain(e))
        })
    }

    fn inspect_window<'a>(
        &'a self,
        input: ComputerInspectWindowInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerInspectWindowResult> {
        Box::pin(async move {
            self.driver
                .inspect_window(input, cancel)
                .await
                .map_err(|e| self.explain(e))
        })
    }
}
