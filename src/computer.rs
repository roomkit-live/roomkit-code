//! The host-selected desktop and the setup errors RoomKit Code can act on.
use std::{io::ErrorKind, path::Path};

use roomkit_tools_computer_use::{
    ComputerActInput, ComputerActResult, ComputerBackend, ComputerFuture,
    ComputerInspectWindowInput, ComputerInspectWindowResult, ComputerListWindowsInput,
    ComputerListWindowsResult, CuaDriver,
};
use roomkit_tools_core::ToolError;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(crate) struct DesktopDriver {
    driver: CuaDriver,
    launcher: String,
    /// Aliases for one endpoint must share the same desktop queue.
    pub(crate) queue_key: String,
    pub(crate) explicit: bool,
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
            queue_key: crate::digest::sha256_hex(serde_json::json!([command, args]).to_string()),
            driver: CuaDriver::new(command, args),
            launcher,
            explicit: true,
        }
    }

    pub(crate) fn space(reference: &str) -> Result<Self, String> {
        Ok(Self {
            queue_key: format!("space:{reference}"),
            driver: CuaDriver::for_space(reference).map_err(|e| e.to_string())?,
            launcher: "cua".into(),
            explicit: true,
        })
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
                 Install the launcher on the host, or open /machines to select a Space or configure the launcher path. \
                 For a TOML launch, check [computer].command in the file passed to --config."
            ),
            ErrorKind::PermissionDenied => format!(
                "The host denied permission to execute Cua launcher '{launcher}'. \
                 Check its executable permissions and the launcher path in /machines or [computer].command."
            ),
            _ => format!(
                "Unable to {operation} using launcher '{launcher}'. \
                 Check the launcher in /machines or in the file passed to --config. \
                 Verify the launcher serves Cua Driver over MCP stdio on the intended desktop. \
                 For a Space, check that it is running and reachable."
            ),
        };
        // The RoomKit adapter shares this message with the model and tool card.
        // Raw transport errors, host paths and launcher arguments stay private.
        ToolError::UnsupportedResource(format!(
            "{message} Use Test connection in /machines. For a saved machine use roomkit-code --check-computer <name>, or pass the same --config as the launch."
        ))
    }
}

impl Default for DesktopDriver {
    fn default() -> Self {
        Self {
            queue_key: "local".into(),
            driver: CuaDriver::detect_local()
                .unwrap_or_else(|| CuaDriver::new("cua-driver".into(), vec!["mcp".into()])),
            launcher: "cua-driver".into(),
            explicit: false,
        }
    }
}

impl ComputerBackend for DesktopDriver {
    fn is_available(&self) -> bool {
        self.driver.is_available()
    }

    fn act<'a>(
        &'a self,
        input: ComputerActInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerActResult> {
        Box::pin(async move {
            self.driver
                .act(input, cancel)
                .await
                .map_err(|e| self.explain(e))
        })
    }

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
