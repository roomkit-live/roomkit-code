//! MCP configuration, connection workflow and per-agent exposure belong to the
//! host: it names the selected tools `mcp__<server>__<tool>`, serves only those,
//! and closes the servers. The protocol and each stdio server's process group are
//! roomkit-mcp's; there is no application tool implementation here.
mod action;
mod config;
mod connect;
mod forms;
mod oauth;
pub(super) use oauth::forget as forget_login;
mod paste;
mod runtime;
mod startup;
mod ui;
mod variables;

use super::*;
use action::{Action, ToolsPage};
pub(crate) use config::valid_id;
pub(super) use config::{Server, Servers};
use roomkit_tui::protocol::{Command, Request};
use roomkit_tui_engine::CommandResult;
pub(crate) use runtime::McpTools;
pub(crate) use runtime::Service;

impl Service {
    /// Refuses to delete server `id` while this application holds a
    /// connection to it.
    async fn refuse_while_held(&self, id: &str) -> Result<(), String> {
        let connections = self.connections.lock().await;
        if connections.get(id).is_some_and(|c| c.server.is_some()) {
            return Err("Disconnect this MCP server before deleting it".into());
        }
        Ok(())
    }
}

impl Profiles {
    pub async fn mcp(
        self: &Arc<Self>,
        kit: &RoomKit<SqliteStore>,
        request: Request,
        current: SessionConfig,
    ) -> Result<CommandResult, String> {
        // A submitted form saves a server, then connects it.
        let arguments = match request.command {
            Command::Invoke { arguments, .. } => arguments,
            Command::SubmitForm { form, values, .. } => {
                return self.save_mcp(kit, current, &form, &values).await;
            }
            _ => return Err("Unsupported MCP request".into()),
        };
        let action = Action::parse(&arguments)?;
        let mut state = self.state.lock().await;
        // Only what writes the profile files holds the cross-process edit
        // lease: a menu left open here must not block an edit elsewhere.
        let _lease = action
            .mutates()
            .then(|| state.store.edit_lease())
            .transpose()?;
        if let Action::ConfirmDelete { id, token } = action {
            return self.delete_server(&mut state, &current, id, token).await;
        }
        // Closing the panel reads nothing: a damaged mcp.json must not keep
        // it open.
        if action == Action::Close {
            state.pending.take_if(|p| match p {
                PendingUi::McpForm { room, .. } | PendingUi::DeleteMcp { room, .. } => {
                    room == current.room.as_str()
                }
                _ => false,
            });
            return Ok(CommandResult::Events(Vec::new()));
        }
        state.pending = None;
        state.store.reload_servers()?;
        state.reload_agents()?;
        let server = |state: &State, id: &str| {
            let found = state.store.servers().servers.get(id).cloned();
            found.ok_or("Unknown MCP server; open /mcp")
        };
        let runtime = &self.mcp_service;
        match action {
            Action::Close | Action::ConfirmDelete { .. } => Ok(CommandResult::Events(Vec::new())),
            Action::List => Ok(ui::list(&state, &current, runtime).await),
            Action::Add => forms::form(&mut state, &current, None, false),
            Action::AddHttp => forms::form(&mut state, &current, None, true),
            Action::Show(id) => {
                let server = server(&state, id)?;
                ui::detail(&state, &current, runtime, &server, None).await
            }
            Action::Tools { id, page } => {
                let server = server(&state, id)?;
                let page = Some(ToolsPage::open(page));
                ui::detail(&state, &current, runtime, &server, page).await
            }
            Action::Edit(id) => {
                let server = server(&state, id)?;
                let http = server.transport.is_http();
                forms::form(&mut state, &current, Some(&server), http)
            }
            Action::Delete(id) => {
                let server = server(&state, id)?;
                self.mcp_service.refuse_while_held(id).await?;
                ui::confirm_delete(&mut state, &current, &server)
            }
            Action::ForgetLogin(id) => {
                let server = server(&state, id)?;
                let _operation = runtime
                    .operation
                    .try_lock()
                    .map_err(|_| "Wait for the current connection attempt to finish")?;
                runtime.refuse_while_held(id).await?;
                oauth::forget(
                    &crate::storage::project_directory(&self.state_dir, &self.workspace),
                    id,
                )?;
                ui::detail(&state, &current, runtime, &server, None).await
            }
            Action::Connect(id) | Action::Disconnect(id) => {
                let server = server(&state, id)?;
                let connect = matches!(action, Action::Connect(_));
                self.reconnect(kit, &mut state, current, server, connect)
                    .await
            }
            Action::Enable(id) => {
                let server = server(&state, id)?;
                self.select_tools(kit, &mut state, &current, &server, Selection::All)
                    .await
            }
            Action::Disable(id) => {
                let server = server(&state, id)?;
                self.select_tools(kit, &mut state, &current, &server, Selection::None)
                    .await
            }
            Action::Toggle { id, tool, page } => {
                let server = server(&state, id)?;
                let selection = Selection::Toggle { tool, page };
                self.select_tools(kit, &mut state, &current, &server, selection)
                    .await
            }
        }
    }
}

/// Which of a server's tools the current agent is to be served.
#[derive(Clone, Copy)]
enum Selection<'a> {
    All,
    None,
    /// One tool, on or off; the tools are then shown again from `page`.
    Toggle {
        tool: &'a str,
        page: ToolsPage,
    },
}

impl Profiles {
    async fn save_mcp(
        self: &Arc<Self>,
        kit: &RoomKit<SqliteStore>,
        current: SessionConfig,
        form: &str,
        values: &roomkit_tui::protocol::FormValues,
    ) -> Result<CommandResult, String> {
        let mut state = self.state.lock().await;
        let _lease = state.store.edit_lease()?;
        let (server, connector) =
            match forms::submit(&mut state, &current, form, values, &self.workspace)? {
                forms::Submission::Edit(page) => return Ok(page),
                forms::Submission::Connect(server, connector) => (server, connector),
            };
        let http = server.transport.is_http();
        let connector = Some(connector);
        Ok(self.connection_execution(kit, current, *server, connector, http))
    }

    /// `/mcp confirm-delete:<id>:<revision>`: deletes the server the
    /// person confirmed, as it was when they were asked.
    async fn delete_server(
        &self,
        state: &mut State,
        current: &SessionConfig,
        id: &str,
        revision: &str,
    ) -> Result<CommandResult, String> {
        let _operation = self
            .mcp_service
            .operation
            .try_lock()
            .map_err(|_| "Wait for the current connection attempt to finish")?;
        self.mcp_service.refuse_while_held(id).await?;
        let result = ui::delete(state, current, id, revision)?;
        self.mcp_service.connections.lock().await.remove(id);
        if self.gui {
            return Ok(ui::list(state, current, &self.mcp_service).await);
        }
        Ok(result)
    }

    /// `/mcp connect:<id>` and `disconnect:<id>`: the cancellable work that
    /// opens `server`'s connection, or closes it.
    async fn reconnect(
        self: &Arc<Self>,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: SessionConfig,
        mut server: config::Server,
        connect: bool,
    ) -> Result<CommandResult, String> {
        let command = if connect {
            Some(oauth::Connector::new(&server, &self.workspace)?)
        } else {
            None
        };
        if connect && self.mcp_service.connection(&server.id).await.is_some() {
            return Err("This MCP server is already connected".into());
        }
        let http = server.transport.is_http();
        if !connect && server.reconnect_on_start != Some(false) {
            server.reconnect_on_start = Some(false);
            state.store.save_server(server.clone())?;
        }
        Ok(self.connection_execution(kit, current, server, command, http))
    }

    /// `/mcp enable:<id>`, `disable:<id>` and `toggle:<id>:<tool>`: changes
    /// which of `server`'s tools the current agent is served, then shows
    /// the server again.
    async fn select_tools(
        &self,
        kit: &RoomKit<SqliteStore>,
        state: &mut State,
        current: &SessionConfig,
        server: &config::Server,
        selection: Selection<'_>,
    ) -> Result<CommandResult, String> {
        let id = server.id.as_str();
        let mut agent = state
            .store
            .agent(current.agent.as_str())
            .ok_or("Configure an agent first")?
            .clone();
        if let Selection::None = selection {
            agent.mcp.insert(id.into(), Vec::new());
        } else {
            let connections = self.mcp_service.connections.lock().await;
            let live = connections
                .get(id)
                .and_then(|c| c.server.as_ref())
                .filter(|s| s.connected())
                .ok_or("Connect the server before selecting its tools")?;
            let available = ui::available(&self.mcp_service, id, live);
            if let Selection::Toggle { tool, .. } = selection {
                if !available.iter().any(|t| t.name == tool) {
                    return Err("Tool is no longer available".into());
                }
                let names = agent.mcp.entry(id.into()).or_default();
                if names.iter().any(|n| n == tool) {
                    names.retain(|n| n != tool);
                } else {
                    names.push(tool.into());
                    names.sort();
                }
            } else {
                let all = available.iter().map(|t| t.name.clone()).collect();
                agent.mcp.insert(id.into(), all);
            }
        }
        self.update_configuration(kit, state, &agent).await?;
        let selected = agent.mcp.get(id).map_or(0, Vec::len);
        let fields = serde_json::json!({"agent": agent.id, "server": id, "tools": selected});
        self.diagnostics.record("mcp_selection", fields, None);
        let tools = match selection {
            Selection::Toggle { page, .. } => Some(page),
            _ => None,
        };
        ui::detail(state, current, &self.mcp_service, server, tools).await
    }
}

impl Service {
    pub(super) async fn sidebar(
        &self,
        servers: &[(String, String)],
        agent: Option<&Agent>,
    ) -> roomkit_tui::protocol::SidebarSection {
        use roomkit_tui::protocol::{SidebarContent, SidebarEntry, SidebarSection, SidebarTone};
        let connections = self.connections.lock().await;
        let mut entries = Vec::new();
        for (id, name) in servers {
            let connection = connections.get(id);
            let live = connection
                .and_then(|c| c.server.as_ref())
                .filter(|s| s.connected());
            let names = agent
                .and_then(|a| a.mcp.get(id))
                .map_or(&[][..], Vec::as_slice);
            let available = live.and_then(|s| s.get_tools().ok()).unwrap_or_default();
            let enabled = names
                .iter()
                .filter(|name| available.iter().any(|tool| &tool.name == *name))
                .count();
            entries.push(
                SidebarEntry::new(format!("{} {name}", if live.is_some() { "●" } else { "○" }))
                    .with_detail(format!(
                        "{} · {enabled} active tools",
                        connection.map_or("Disconnected", |c| c.status())
                    ))
                    .with_tone(if live.is_some() {
                        SidebarTone::Success
                    } else {
                        SidebarTone::Warning
                    })
                    .with_action(super::sidebar::action("mcp", Action::Show(id).to_string())),
            );
        }
        if entries.is_empty() {
            entries.push(SidebarEntry::new("No servers configured").with_tone(SidebarTone::Muted));
        }
        SidebarSection::new("MCP servers", SidebarContent::Entries { entries })
            .with_action(super::sidebar::action("mcp", ""))
    }
}
