//! Host ownership outlives agent replacements and is joined at application exit.
use super::super::*;
use roomkit_ai::ToolHandler;
use roomkit_mcp::{AsToolHandlerOptions, McpError, McpToolProvider};
use roomkit_tools_coding_agent::mcp::{named, selected_handler};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct Connection {
    pub server: Option<McpToolProvider>,
    pub status: String,
    pub(super) oauth: Option<Arc<super::oauth::Live>>,
    consumers: tokio::sync::watch::Sender<()>,
}
impl Connection {
    pub(super) fn new(server: Option<McpToolProvider>, status: String) -> Self {
        Self {
            server,
            status,
            consumers: tokio::sync::watch::Sender::new(()),
            oauth: None,
        }
    }

    pub fn status(&self) -> &str {
        match &self.server {
            Some(server) if server.connected() => "Connected",
            Some(_) => "Disconnected · server exited or closed its transport",
            None => &self.status,
        }
    }
}

type Retiring = (tokio::sync::watch::Sender<()>, tokio::task::JoinHandle<()>);

struct Change {
    connected: bool,
    legacy: bool,
    refresh: bool,
    retiring: Option<Retiring>,
    status: String,
    error: Option<String>,
    outcome: roomkit_tui::protocol::RunOutcome,
}

#[derive(Default)]
pub(crate) struct Service {
    memory_server: Option<String>,
    session: std::sync::OnceLock<(String, BTreeMap<String, Connection>)>,
    pub(super) connections: Mutex<BTreeMap<String, Connection>>,
    pub(super) operation: Mutex<()>,
    pub(super) stop: CancellationToken,
    retiring: tokio_util::task::TaskTracker,
}
impl Service {
    pub(crate) fn with_memory(server: Option<&str>) -> Self {
        Self {
            memory_server: server.map(str::to_owned),
            ..Self::default()
        }
    }

    pub(super) fn reserved(&self, server: &str, tool: &str) -> bool {
        self.memory_server.as_deref() == Some(server) && tool == "memory"
    }

    pub(crate) async fn connection(&self, id: &str) -> Option<McpToolProvider> {
        self.connections
            .lock()
            .await
            .get(id)?
            .server
            .clone()
            .filter(McpToolProvider::connected)
    }

    pub(crate) async fn memory_connection(
        &self,
        id: &str,
    ) -> Result<(McpToolProvider, Option<super::oauth::GrantLease>), String> {
        let entry = self.connections.lock().await.get(id).cloned();
        let Some(Connection {
            server: Some(server),
            oauth,
            ..
        }) = entry
        else {
            return Err(format!("Project memory is offline. Connect {id} in /mcp."));
        };
        let guard = match oauth {
            Some(live) => Some(live.ready(&server).await?),
            None => None,
        };
        if !server.connected() {
            return Err(format!("Project memory is offline. Connect {id} in /mcp."));
        }
        Ok((server, guard))
    }

    async fn replace(
        &self,
        server: &super::Server,
        workspace: &std::path::Path,
        connector: Option<McpToolProvider>,
        oauth: Option<Arc<super::oauth::Live>>,
        replace_once_connected: bool,
        stopped: impl Future<Output = ()> + Send,
    ) -> Change {
        let id = server.id.as_str();
        let (mut previous, kept) = {
            let mut connections = self.connections.lock().await;
            let kept = replace_once_connected
                && connector.is_some()
                && connections
                    .get(id)
                    .and_then(|c| c.server.as_ref())
                    .is_some_and(McpToolProvider::connected);
            let previous = if kept {
                connections.get(id).cloned()
            } else {
                connections.remove(id)
            };
            (previous, kept)
        };
        if !kept && let Some(old) = previous.take() {
            if let Some(live) = old.oauth {
                live.cancel();
            }
            if let Some(server) = old.server {
                server.close().await;
            }
        }
        let attempt = match connector {
            Some(connector) => {
                let opening = server.connect(connector, workspace, stopped);
                Attempt::connect(id, opening, previous.take()).await
            }
            None => Attempt::disconnected(),
        };
        let Attempt {
            mut connection,
            connected,
            legacy,
            status,
            error,
            outcome,
        } = attempt;
        if connected {
            connection.oauth = oauth;
        }
        let replaced = self
            .connections
            .lock()
            .await
            .insert(id.to_owned(), connection);
        let retiring = replaced
            .filter(|_| kept && connected)
            .and_then(|old| self.retire(old));
        Change {
            connected,
            legacy,
            refresh: !kept || connected,
            retiring,
            status,
            error,
            outcome,
        }
    }

    fn retire(&self, previous: Connection) -> Option<Retiring> {
        let server = previous.server?;
        let consumers = previous.consumers.clone();
        let stop = self.stop.clone();
        let closed = self.retiring.spawn(async move {
            tokio::select! {
                () = stop.cancelled() => {},
                () = previous.consumers.closed() => {},
            }
            if let Some(live) = previous.oauth {
                live.cancel();
            }
            server.close().await;
        });
        Some((consumers, closed))
    }

    pub async fn close(&self) {
        self.stop.cancel();
        let _operation = self.operation.lock().await;
        let connections = std::mem::take(&mut *self.connections.lock().await);
        self.retiring.close();
        for entry in connections.into_values() {
            if let Some(server) = entry.server {
                server.close().await;
            }
        }
        if let Some((_, servers)) = self.session.get() {
            for entry in servers.values() {
                if let Some(server) = &entry.server {
                    server.close().await;
                }
            }
        }
        self.retiring.wait().await;
    }

    pub fn has_session_tools(&self, room: &str) -> bool {
        self.session.get().is_some_and(|(scope, _)| scope == room)
    }

    pub async fn selected(
        &self,
        profile: &model::Agent,
        room: Option<&str>,
    ) -> Result<Vec<McpTools>, String> {
        let connections = self.connections.lock().await;
        let mut selected = Vec::new();
        for (id, names) in &profile.mcp {
            if let Some(entry) = connections.get(id) {
                selected.extend(
                    entry.tools(id, |name| !self.reserved(id, name) && names.contains(name))?,
                );
            }
        }
        if let Some((scope, servers)) = self.session.get()
            && room == Some(scope.as_str())
        {
            for (id, entry) in servers {
                selected.extend(entry.tools(id, |_| true)?);
            }
        }
        Ok(selected)
    }
}

impl Connection {
    fn tools(
        &self,
        id: &str,
        selected: impl Fn(&String) -> bool,
    ) -> Result<Option<McpTools>, String> {
        let Some(server) = self.server.as_ref().filter(|s| s.connected()) else {
            return Ok(None);
        };
        // A reconnected server may remove tools. Never silently select new ones.
        // A listing that fails is said: an agent assembled without the
        // tools it selected would run without anyone knowing why.
        let listed = server
            .get_tools()
            .map_err(|_| format!("MCP server {id} did not list its tools; reconnect it in /mcp"))?;
        let tools: Vec<AiTool> = listed
            .into_iter()
            .filter(|tool| selected(&tool.name))
            .map(|tool| named(id, tool))
            .collect();
        if tools.is_empty() {
            return Ok(None);
        }
        let handler = server
            .as_tool_handler(AsToolHandlerOptions::default())
            .map_err(|_| "Invalid MCP tool selection")?;
        let handler = match &self.oauth {
            Some(live) => live.handler(server.clone(), handler),
            None => handler,
        };
        let served = tools.iter().map(|tool| tool.name.clone()).collect();
        Ok(Some(McpTools {
            label: id.to_owned(),
            instructions: server.instructions().ok().flatten(),
            tools,
            handler: selected_handler(served, handler, self.consumers.subscribe()),
        }))
    }
}

/// The tools of one MCP server an agent selected, as the model calls them,
/// `mcp__<server>__<tool>`, and what serves them.
#[derive(Clone)]
pub(crate) struct McpTools {
    /// The server's ID, its label in the aliases and in the instructions.
    pub label: String,
    /// What the server published on how to use its tools.
    pub instructions: Option<String>,
    pub tools: Vec<AiTool>,
    pub handler: ToolHandler,
}

pub(super) fn failure(error: &McpError) -> &'static str {
    match error {
        McpError::Http {
            status: Some(401), ..
        } => {
            "Authentication required or rejected · edit the connection to choose OAuth 2.0 or check its credentials"
        }
        McpError::Http {
            status: Some(403), ..
        } => "The MCP endpoint refused access · check the OAuth scopes or credential permissions",
        McpError::Http {
            status: Some(404), ..
        } => "MCP endpoint not found or session expired · check the URL and reconnect",
        McpError::Http {
            status: Some(429), ..
        } => "MCP endpoint rate limit reached · try again later",
        McpError::Http { reason, .. } => reason,
        McpError::Cancelled => "Connection cancelled",
        McpError::Spawn { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            "Program not found · check its executable and PATH"
        }
        McpError::Spawn { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => {
            "Permission denied while starting the program"
        }
        McpError::Spawn { .. } => "Could not start the program",
        McpError::Timeout { .. } => {
            "Connection timed out · check the program, arguments and required environment"
        }
        McpError::Handshake { .. } => {
            "The program stopped or did not answer as an MCP server · run its command in a terminal to see why"
        }
        McpError::Listing { .. } => "MCP tool discovery failed",
        _ => "Invalid MCP configuration",
    }
}

/// How opening a server's connection, or closing it, ended.
struct Attempt {
    /// What the runtime holds for the server from now on: the new
    /// connection, the previous one kept when the new one failed, or none.
    connection: Connection,
    /// The new connection answered: a kept previous one is no success.
    connected: bool,
    /// The handshake of the earlier MCP revisions alone opened it.
    legacy: bool,
    /// What the diagnostics record of the attempt.
    status: String,
    error: Option<String>,
    outcome: roomkit_tui::protocol::RunOutcome,
}

impl Attempt {
    fn disconnected() -> Self {
        Self {
            connection: Connection::new(None, "Disconnected".into()),
            connected: false,
            legacy: false,
            status: "Disconnected".into(),
            error: None,
            outcome: roomkit_tui::protocol::RunOutcome::Completed,
        }
    }

    /// Waits for `opening`, the new connection of server `id`. `previous`,
    /// a connection kept open meanwhile, is closed once the new one
    /// answers, and stays the server's when it does not.
    async fn connect(
        id: &str,
        opening: impl Future<Output = Result<(McpToolProvider, bool), McpError>>,
        previous: Option<Connection>,
    ) -> Self {
        use roomkit_tui::protocol::RunOutcome;
        match opening.await {
            Ok((provider, legacy)) => Self {
                connection: Connection::new(Some(provider), "Connected".into()),
                connected: true,
                legacy,
                status: "Connected".into(),
                error: None,
                outcome: RunOutcome::Completed,
            },
            Err(cause) => {
                let message = failure(&cause).to_string();
                let kept = previous.filter(|c| c.server.is_some());
                let cancelled = matches!(cause, McpError::Cancelled);
                let next = if kept.is_some() {
                    "the previous connection is kept until /mcp reconnects"
                } else {
                    "open /mcp to edit or reconnect"
                };
                let status = if kept.is_some() {
                    format!("{message} · previous connection kept")
                } else {
                    message.clone()
                };
                Self {
                    connection: kept.unwrap_or_else(|| Connection::new(None, message.clone())),
                    connected: false,
                    legacy: false,
                    status,
                    error: (!cancelled)
                        .then(|| format!("{id}: {message}. Configuration is saved; {next}.")),
                    outcome: if cancelled {
                        RunOutcome::Interrupted
                    } else {
                        RunOutcome::Completed
                    },
                }
            }
        }
    }
}

impl Profiles {
    /// Both form saves and explicit connections use cancellable host work.
    /// `replace_once_connected` keeps a live connection until the new one
    /// answers, and when it does not: an HTTP endpoint's, which two clients
    /// can reach at once. A stdio server's process is stopped first, as
    /// before: two instances of one program may contend for what it locks.
    pub(super) fn connection_execution(
        self: &Arc<Self>,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        server: super::Server,
        connector: Option<super::oauth::Connector>,
        replace_once_connected: bool,
    ) -> roomkit_tui_engine::CommandResult {
        use roomkit_tui::protocol::{Item, Message, RunOutcome};
        use roomkit_tui_engine::{CommandExecution, CommandResult};
        let profiles = self.clone();
        let kit = kit.clone();
        CommandResult::Execute(CommandExecution::new(
            format!("mcp-{}", uuid::Uuid::new_v4()).as_str().into(),
            move |mut context| async move {
                let id = &server.id;
                let runtime = &profiles.mcp_service;
                let _operation = runtime.operation.lock().await;
                if runtime.stop.is_cancelled() {
                    return Ok(RunOutcome::Interrupted);
                }
                let activate = connector.is_some();
                if activate {
                    profiles.diagnostics.record(
                        "mcp_connecting",
                        serde_json::json!({"room":current.room.as_str(),"server":id}),
                        None,
                    );
                }
                let (connector, oauth) = match connector {
                    None => (None, None),
                    Some(connector) => {
                        let directory = crate::storage::project_directory(
                            &profiles.state_dir,
                            &profiles.workspace,
                        );
                        tokio::select! {
                            () = context.cancelled() => return Ok(RunOutcome::Interrupted),
                            () = runtime.stop.cancelled() => return Ok(RunOutcome::Interrupted),
                            result = connector.authorize(&directory, &profiles.workspace, runtime.stop.child_token(),super::oauth::SignIn::Interactive) => match result {
                                Ok((server, oauth)) => (Some(server), oauth),
                                Err(reason) => {
                                    profiles.diagnostics.record(
                                        "mcp_connection",
                                        serde_json::json!({"room":current.room.as_str(),"server":id,"status":reason}),
                                        None,
                                    );
                                    return Err(reason);
                                }
                            },
                        }
                    }
                };
                let stopped = async {
                    tokio::select! { () = context.cancelled() => {}, () = runtime.stop.cancelled() => {} }
                };
                let Change {
                    connected,
                    legacy,
                    refresh,
                    retiring,
                    status,
                    error,
                    outcome,
                } = runtime
                    .replace(
                        &server,
                        &profiles.workspace,
                        connector,
                        oauth,
                        replace_once_connected,
                        stopped,
                    )
                    .await;
                profiles.diagnostics.record(
                    "mcp_connection",
                    serde_json::json!({"room":current.room.as_str(),"server":id,"status":status}),
                    None,
                );
                let refreshed = if refresh && !runtime.stop.is_cancelled() {
                    let settled = (activate && connected).then(|| super::Server {
                        reconnect_on_start: Some(true),
                        legacy,
                        ..server.clone()
                    });
                    profiles.refresh_mcp(&kit, &current, &server, settled).await
                } else {
                    Ok(None)
                };
                // Complete an idle HTTP session's DELETE before acknowledging
                // the reconnect; a delegated turn can hold it until it exits.
                if let Some((consumers, closed)) = retiring
                    && consumers.receiver_count() == 0
                {
                    let _ = closed.await;
                }
                if let Some(note) = refreshed? {
                    // Only exceptional setup results need a transcript note; the
                    // normal path finishes with the existing execution status.
                    context.publish(Item::Message(Message::new(
                        format!("mcp-{}", uuid::Uuid::new_v4()).as_str(),
                        "mcp",
                        note,
                    )));
                }
                if let Some(error) = error {
                    Err(error)
                } else {
                    Ok(outcome)
                }
            },
        ))
    }

    /// Gives the agents that use the server `id` its connection as it now
    /// stands: the one `current` shows first, then the others, which hold the
    /// previous connection whatever became of the shown one. A server just
    /// connected has its tools selected for the first, and is saved as
    /// `settled`, for the next start.
    async fn refresh_mcp(
        &self,
        kit: &RoomKit<SqliteStore>,
        current: &SessionConfig,
        server: &super::Server,
        settled: Option<super::Server>,
    ) -> Result<Option<String>, String> {
        let id = server.id.as_str();
        let activate = settled.is_some();
        let mut state = self.state.lock().await;
        let shown = current.agent.as_str();
        let affected: Vec<_> = state
            .store
            .agents()
            .into_iter()
            .filter(|(agent, _)| agent.id == shown || agent.mcp.contains_key(id))
            .map(|(agent, _)| agent.id)
            .collect();
        let reload = state.store.edit_lease().and_then(|lease| {
            state.reload_agents()?;
            state.reload_providers()?;
            Ok(lease)
        });
        let _lease = match reload {
            Ok(lease) => lease,
            Err(error) => {
                for agent in affected {
                    self.invalidate_mcp(&mut state, &agent);
                }
                return Err(error);
            }
        };
        let refreshed = self
            .refresh_shown(kit, &mut state, shown, id, activate)
            .await;
        if refreshed.is_err() {
            self.invalidate_mcp(&mut state, shown);
        }
        self.reinstall_others(kit, &mut state, shown, |other| other.mcp.contains_key(id))
            .await;
        let note = refreshed?;
        if let Some(settled) = settled.filter(|settled| settled != server) {
            state.store.reload_servers()?;
            if state.store.servers().servers.get(id) == Some(server) {
                state.store.save_server(settled)?;
            }
        }
        Ok(note)
    }

    fn invalidate_mcp(&self, state: &mut State, id: &str) {
        if !self.resources.tasks.agent_running(id) {
            state.runtime.disable_configuration(id);
        }
        state.runtime.outdated.insert(id.to_owned());
    }

    /// Assembles the agent `shown` again on the server `id`, with the note
    /// its transcript reads when the result is not the usual one.
    async fn refresh_shown(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        shown: &str,
        id: &str,
        activate: bool,
    ) -> Result<Option<String>, String> {
        let Some(mut profile) = state.store.agent(shown) else {
            return Ok(activate.then(||format!("MCP server {id} connected. Configure an agent with /agents, then choose its tools in /mcp.")));
        };
        let selects = activate && !profile.mcp.contains_key(id);
        if selects {
            self.select_first_tools(&mut profile, id).await;
        }
        let changed = selects && profile.mcp.contains_key(id);
        profile.validate()?;
        let provider = state
            .store
            .provider(&profile.provider)
            .ok_or("Unknown provider")?;
        let (agent, tools) = self.assemble(&profile, provider).await?;
        if changed {
            state.update_agent(profile.clone())?;
            self.diagnostics.record("mcp_selection",serde_json::json!({"agent":profile.id,"server":id,"tools":profile.mcp.get(id).map_or(0,Vec::len),"automatic":true}),None);
        }
        self.installed(kit, state, &profile.id, agent, tools)
            .await?;
        Ok(None)
    }

    /// Snapshot this server's tools when the agent first opts in. Reconnecting
    /// uses that selection, even if the server has since added more tools.
    async fn select_first_tools(&self, profile: &mut Agent, id: &str) {
        let Some(server) = self.mcp_service.connection(id).await else {
            return;
        };
        let names = super::ui::available(&self.mcp_service, id, &server)
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        profile.mcp.insert(id.to_owned(), names);
    }
}

mod session;
