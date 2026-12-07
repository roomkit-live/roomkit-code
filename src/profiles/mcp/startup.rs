//! Restore the project's private connections before assembling its first agent.
use super::{
    Profiles, Server,
    oauth::{Connector, SignIn},
    runtime::{Connection, failure},
};
use std::{collections::BTreeSet, path::Path, time::Duration};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

impl Profiles {
    pub(crate) async fn restore_mcp(&self) {
        let servers = {
            let state = self.state.lock().await;
            let selected: BTreeSet<_> = state
                .store
                .agents()
                .into_iter()
                .flat_map(|(agent, _)| {
                    agent
                        .mcp
                        .into_iter()
                        .filter_map(|(id, names)| (!names.is_empty()).then_some(id))
                })
                .collect();
            state
                .store
                .servers()
                .servers
                .values()
                .filter(|server| {
                    server.reconnect_on_start.unwrap_or_else(|| {
                        selected.contains(&server.id)
                            || self.mcp_service.reserved(&server.id, "memory")
                    })
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut pending = JoinSet::new();
        let directory = crate::storage::project_directory(&self.state_dir, &self.workspace);
        for server in servers {
            let (workspace, directory, stop) = (
                self.workspace.clone(),
                directory.clone(),
                self.mcp_service.stop.child_token(),
            );
            pending.spawn(async move {
                let connection = open(&server, &workspace, &directory, stop)
                    .await
                    .unwrap_or_else(|reason| Connection::new(None, reason));
                (server.id, connection)
            });
        }
        while let Some(result) = pending.join_next().await {
            match result {
                Ok((id, entry)) => {
                    self.diagnostics.record(
                        "mcp_connection",
                        serde_json::json!({"server":id,"status":entry.status(),"startup":true}),
                        None,
                    );
                    self.mcp_service.connections.lock().await.insert(id, entry);
                }
                Err(_) => self.diagnostics.record(
                    "mcp_restore_failed",
                    serde_json::json!({}),
                    Some("Connection task did not finish"),
                ),
            }
        }
    }
}

async fn open(
    server: &Server,
    workspace: &Path,
    directory: &Path,
    stop: CancellationToken,
) -> Result<Connection, String> {
    let connector = Connector::new(server, workspace)?;
    let (provider, oauth) = tokio::time::timeout(
        Duration::from_secs(server.timeout_seconds),
        connector.authorize(directory, workspace, stop.clone(), SignIn::SavedOnly),
    )
    .await
    .map_err(|_| "Timed out restoring MCP authorization · reconnect in /mcp")??;
    let (provider, _) = server
        .connect(provider, workspace, stop.cancelled())
        .await
        .map_err(|err| failure(&err).to_owned())?;
    let mut entry = Connection::new(Some(provider), "Connected".into());
    entry.oauth = oauth;
    Ok(entry)
}
