//! Opening a server's connection, whatever MCP revision its SDK knows.
use super::Server;
use roomkit_mcp::{McpError, McpToolProvider};
use std::{future::Future, path::Path, pin::pin};

impl Server {
    /// Connects `provider`, this server's, until `stopped`, and tells whether
    /// the handshake of the earlier MCP revisions opened it, without the
    /// discovery of 2026-07-28. A stdio server may stop on a method its SDK
    /// does not know, which leaves nothing to fall back on: it is started
    /// once more, the other way.
    pub(super) async fn connect(
        &self,
        provider: McpToolProvider,
        workspace: &Path,
        stopped: impl Future<Output = ()> + Send,
    ) -> Result<(McpToolProvider, bool), McpError> {
        let mut stopped = pin!(stopped);
        let failed = match provider.connect_until(stopped.as_mut()).await {
            Ok(()) => return Ok((provider, self.legacy)),
            Err(failed) => failed,
        };
        if self.transport.is_http() || !matches!(failed, McpError::Handshake { .. }) {
            return Err(failed);
        }
        let mut other = self.clone();
        other.legacy = !self.legacy;
        let Ok(provider) = other.connection(workspace) else {
            return Err(failed);
        };
        provider.connect_until(stopped).await?;
        Ok((provider, other.legacy))
    }
}
