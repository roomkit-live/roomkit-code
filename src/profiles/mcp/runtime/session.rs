//! Editor-supplied MCP servers belong to one conversation and live only in memory.

use super::{Connection, Service, failure};
use agent_client_protocol::v1::schema::McpServer;
use roomkit_mcp::{FromCommandOptions, McpEnvironment, McpToolProvider};
use std::collections::BTreeMap;
use std::path::Path;
use tokio_util::sync::CancellationToken;

impl Service {
    pub(crate) async fn connect_session(
        &self,
        room: &str,
        workspace: &Path,
        servers: Vec<McpServer>,
        stop: &CancellationToken,
    ) -> Result<(), String> {
        if servers.is_empty() {
            return Ok(());
        }
        let mut entries = BTreeMap::new();
        for server in servers {
            let McpServer::Stdio(server) = server else {
                return Err("Only stdio MCP servers are supported".into());
            };
            if !server.command.is_absolute() {
                return Err("An MCP command must be an absolute path".into());
            }
            // Saved profiles allow no underscores in server IDs. Keep the
            // editor's namespace disjoint even when both name a server alike.
            let label = if super::super::valid_id(&server.name) {
                format!("acp_{}", server.name)
            } else {
                format!(
                    "acp_id_{}",
                    &crate::digest::sha256_hex(server.name.as_bytes())[..20]
                )
            };
            let mut env = BTreeMap::new();
            for pair in server.env {
                if pair.name.is_empty()
                    || pair.name.contains(['=', '\0'])
                    || pair.value.contains('\0')
                    || env.insert(pair.name.into(), pair.value.into()).is_some()
                {
                    return Err("Invalid or duplicate MCP environment variable".into());
                }
            }
            let options = FromCommandOptions {
                args: server.args.into_iter().map(Into::into).collect(),
                env: Some(McpEnvironment::new(env)),
                cwd: Some(workspace.to_owned()),
                label: Some(label.clone()),
                ..Default::default()
            };
            let provider = McpToolProvider::from_command(server.command, options)
                .map_err(|_| "Invalid stdio MCP configuration")?;
            if entries
                .insert(label, Connection::new(Some(provider), "Connected".into()))
                .is_some()
            {
                return Err("Duplicate MCP server name".into());
            }
        }
        // Register ownership before starting a child. Application::close
        // cleans up every connection even when a later handshake fails.
        let (_, entries) = self.session.get_or_init(|| (room.to_owned(), entries));
        for entry in entries.values() {
            if let Some(server) = &entry.server {
                server
                    .connect_until(stop.cancelled())
                    .await
                    .map_err(|error| failure(&error))?;
            }
        }
        Ok(())
    }
}
