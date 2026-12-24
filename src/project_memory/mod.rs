//! Project scope, quota and backend choice belong to the host.
mod history;
mod provider;
mod scope;
#[cfg(test)]
mod tests;
mod view;
pub(crate) use history::History;
pub(crate) use provider::AgentProvider;
pub(crate) use view::View;

use crate::resolve::Resolve;
use crate::{config::Settings, profiles::mcp::Service};
use roomkit_tools_core::ToolError;
use roomkit_tools_memory::{FileMemory, MemoryBackend, MemoryFuture, MemoryInput, MemoryTool};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

const QUOTA: usize = 256 * 1024;

#[derive(Default, Deserialize)]
#[serde(tag = "backend", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Config {
    #[default]
    Markdown,
    Mcp {
        server: String,
    },
}
impl Config {
    pub fn checked(self) -> crate::Result<Self> {
        if self
            .server()
            .is_some_and(|id| !crate::profiles::mcp::valid_id(id))
        {
            return Err("Invalid [memory] server ID. Use a saved /mcp connection ID.".into());
        }
        Ok(self)
    }
    pub fn server(&self) -> Option<&str> {
        match self {
            Self::Mcp { server } => Some(server),
            Self::Markdown => None,
        }
    }
}

async fn project_root(workspace: &Path) -> Result<PathBuf, String> {
    let workspace = workspace
        .resolved()
        .map_err(|_| "Cannot resolve workspace for memory")?;
    tokio::task::spawn_blocking(move || {
        let home = std::env::home_dir().and_then(|p| p.resolved().ok());
        repository_scope(&workspace, home.as_deref()).unwrap_or(workspace)
    })
    .await
    .map_err(|_| "Cannot determine the project memory scope".into())
}

/// Keep subdirectories and registered worktrees in the same scope. A checkout
/// can name another repository in its .git file, but cannot register itself
/// in that repository's administrative directory.
fn repository_scope(workspace: &Path, home: Option<&Path>) -> Option<PathBuf> {
    for directory in workspace.ancestors() {
        if Some(directory) == home && directory != workspace {
            break;
        }
        let marker = directory.join(".git");
        let metadata = match marker.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if metadata.is_dir() {
            return (marker.join("HEAD").is_file() && marker.resolved().ok()? == marker)
                .then_some(marker);
        }
        if !metadata.is_file() {
            return None;
        }
        let admin = directory
            .join(git_path(&marker, b"gitdir: ")?)
            .resolved()
            .ok()?;
        let common = admin
            .join(git_path(&admin.join("commondir"), b"")?)
            .resolved()
            .ok()?;
        if admin.parent()? != common.join("worktrees") {
            return None;
        }
        let backlink = admin.join(git_path(&admin.join("gitdir"), b"")?);
        return (backlink.resolved().ok()? == marker).then_some(common);
    }
    None
}

fn git_path(file: &Path, prefix: &[u8]) -> Option<PathBuf> {
    let bytes = crate::storage::read_regular(file, 16 * 1024).ok()?;
    let path = bytes.strip_prefix(prefix)?;
    let path = path.strip_suffix(b"\n").unwrap_or(path);
    let path = path.strip_suffix(b"\r").unwrap_or(path);
    if path.is_empty() {
        return None;
    }
    #[cfg(unix)]
    let path: &std::ffi::OsStr = std::os::unix::ffi::OsStrExt::from_bytes(path);
    #[cfg(windows)]
    let path = std::str::from_utf8(path).ok()?;
    Some(PathBuf::from(path))
}

pub(crate) async fn bind(
    settings: &Settings,
    runtime: &Arc<Service>,
) -> Result<MemoryTool, String> {
    let project = project_root(&settings.workspace).await?;
    let backend: Arc<dyn MemoryBackend> = match &settings.memory {
        Config::Markdown => Arc::new(FileMemory::new(
            crate::storage::project_directory(&settings.state_dir, &project).join("memory"),
            QUOTA,
        )),
        Config::Mcp { server } => Arc::new(RemoteMemory {
            server: server.clone(),
            scope: scope::remote(&settings.state_dir, &project)?,
            runtime: runtime.clone(),
        }),
    };
    Ok(MemoryTool::new(backend))
}

struct RemoteMemory {
    runtime: Arc<Service>,
    server: String,
    scope: String,
}
impl std::fmt::Debug for RemoteMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteMemory")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

impl MemoryBackend for RemoteMemory {
    fn execute<'a>(
        &'a self,
        input: &'a MemoryInput,
        cancel: &'a CancellationToken,
    ) -> MemoryFuture<'a> {
        Box::pin(async move {
            let (server, _grant) = tokio::select! {
                ()=cancel.cancelled()=>return Err(ToolError::Cancelled),
                result=self.runtime.memory_connection(&self.server)=>result.map_err(ToolError::InvalidInput)?,
            };
            let args = serde_json::Map::from_iter([
                ("scope".into(), serde_json::json!(self.scope)),
                ("max_bytes".into(), serde_json::json!(QUOTA)),
                ("input".into(), serde_json::json!(input)),
            ]);
            let raw = tokio::select! {
                () = cancel.cancelled() => return Err(ToolError::Cancelled),
                result = server.call_tool("memory",args,roomkit_mcp::CallToolOptions::default()) => result.map_err(|_| ToolError::InvalidInput("Project memory call failed; check its /mcp connection".into()))?,
            };
            let result: serde_json::Value = serde_json::from_str(&raw).map_err(|_| {
                ToolError::InvalidInput("Memory server returned invalid JSON".into())
            })?;
            if let Some(error) = result.get("error").and_then(|e| e.as_str()) {
                return Err(ToolError::InvalidInput(error.chars().take(250).collect()));
            }
            serde_json::from_value(result).map_err(|_| {
                ToolError::InvalidInput("Memory server returned an invalid note result".into())
            })
        })
    }
}
