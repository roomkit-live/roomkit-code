use super::super::ui::choice;
use super::super::*;
use super::{
    Service,
    action::{Action, ToolsPage},
    config::{Server, Transport},
    variables,
};
use roomkit_mcp::McpToolProvider;
use roomkit_tui::protocol::{
    Choice, Event, PanelDetail, PanelSection, PanelSpec, SettingRole as Role,
};
use roomkit_tui_engine::CommandResult;

fn panel(title: String, body: String, actions: Vec<Choice>) -> PanelSpec {
    PanelSpec::new(uuid::Uuid::new_v4().to_string(), "mcp", title, body)
        .with_actions(actions)
        .with_dismiss(Action::Close.to_string())
}

fn show(current: &SessionConfig, panel: PanelSpec) -> CommandResult {
    CommandResult::Events(vec![Event::Panel {
        conversation: current.room.as_str().into(),
        panel,
    }])
}
pub(super) async fn list(
    state: &State,
    current: &SessionConfig,
    runtime: &Service,
) -> CommandResult {
    let connections = runtime.connections.lock().await;
    let agent = state.store.agent(current.agent.as_str());
    let mut actions = vec![
        choice(
            Action::Add.to_string(),
            "Add a stdio server",
            "Paste a launch command or a JSON configuration",
        )
        .with_setting("", Role::Toolbar, ""),
        choice(
            Action::AddHttp.to_string(),
            "Add an HTTP server",
            "Paste a Streamable HTTP address or a JSON configuration",
        )
        .with_setting("", Role::Toolbar, ""),
    ];
    for (id, server) in &state.store.servers().servers {
        let status = connections.get(id).map_or("Disconnected", |c| c.status());
        let selected = agent
            .as_ref()
            .and_then(|a| a.mcp.get(id))
            .map_or(0, Vec::len);
        let transport = if server.transport.is_http() {
            "Streamable HTTP"
        } else {
            "Local stdio"
        };
        let short = status.split(" · ").next().unwrap_or(status);
        let short = if short.len() > 80 {
            "Connection issue"
        } else {
            short
        };
        actions.push(
            choice(
                Action::Show(id).to_string(),
                server.name(),
                format!("{transport} · {selected} tools selected for this agent · {status}"),
            )
            .with_setting("Servers", Role::Row, short),
        );
    }
    let name = agent.as_ref().map_or(current.agent.as_str(), |a| &a.label);
    let mut spec = panel(
        format!("MCP servers · {name}"),
        "Select a server to inspect its connection and manage tools for this agent.".into(),
        actions,
    );
    if state.store.servers().servers.is_empty() {
        spec = spec.with_empty_state("No MCP servers configured", "To give your agent access to external tools, add a stdio server for a local process or an HTTP server for a remote endpoint.");
    }
    show(current, spec)
}

pub(super) fn available(runtime: &Service, id: &str, server: &McpToolProvider) -> Vec<AiTool> {
    server
        .get_tools()
        .unwrap_or_default()
        .into_iter()
        .filter(|tool| {
            let alias = format!("mcp__{id}__{}", tool.name);
            !runtime.reserved(id, &tool.name)
                && alias.len() <= 128
                && alias
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .collect()
}

/// What a server's panel shows: its connection, the tools it lists, and
/// those the current agent selected.
struct Shown<'a> {
    id: &'a str,
    label: &'a str,
    status: &'a str,
    live: Option<&'a McpToolProvider>,
    tools: Vec<AiTool>,
    names: &'a [String],
}

/// Show the server detail or its requested page of tools.
pub(super) async fn detail(
    state: &State,
    current: &SessionConfig,
    runtime: &Service,
    config: &Server,
    tools_page: Option<ToolsPage>,
) -> Result<CommandResult, String> {
    let connection = runtime.connections.lock().await.get(&config.id).cloned();
    let connection = connection.as_ref();
    let live = connection
        .and_then(|c| c.server.as_ref())
        .filter(|s| s.connected());
    let agent = state.store.agent(current.agent.as_str());
    let selected = agent.as_ref().and_then(|a| a.mcp.get(&config.id));
    let shown = Shown {
        id: &config.id,
        label: config.name(),
        status: connection.map_or("Disconnected", |c| c.status()),
        live,
        tools: live
            .map(|s| available(runtime, &config.id, s))
            .unwrap_or_default(),
        names: selected.map_or(&[][..], Vec::as_slice),
    };
    if let Some(page) = tools_page {
        return Ok(tools_panel(current, &shown, page));
    }
    let agent_name = agent
        .as_ref()
        .map_or(current.agent.as_str(), |a| a.label.as_str());
    let mut body = server_body(agent_name, config, &shown);
    if let Some(oauth) = connection
        .filter(|_| live.is_some())
        .and_then(|c| c.oauth.as_ref())
    {
        let (granted, available) = oauth.permissions().await;
        body.insert(1, oauth_permissions(granted.as_deref(), &available));
    }
    // A server that stopped answering still holds what its connection opened.
    let held = live.is_none() && connection.is_some_and(|c| c.server.is_some());
    let actions = server_actions(
        &shown,
        held,
        connection.is_some_and(|c| c.status() != "Disconnected"),
        matches!(
            config.transport,
            Transport::Http {
                auth: super::config::HttpAuth::OAuth2 { .. },
                ..
            }
        ),
    );
    let plain = body
        .iter()
        .map(|s| s.body.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(CommandResult::Events(vec![Event::Panel {
        conversation: current.room.as_str().into(),
        panel: PanelSpec::new(
            uuid::Uuid::new_v4().to_string(),
            "mcp",
            format!("MCP · {}", shown.label),
            plain,
        )
        .with_actions(actions)
        .with_sections(body)
        .with_dismiss(Action::Close.to_string()),
    }]))
}

fn oauth_permissions(granted: Option<&[String]>, available: &[String]) -> PanelSection {
    let names = |scopes: &[String]| {
        let mut text = scopes.join(" ").replace(char::is_control, " ");
        // Scope hints come from the server. Keep a long catalogue within the panel budget.
        if text.len() > 2048 {
            text.truncate(text.floor_char_boundary(2048));
            text.push('…');
        }
        text
    };
    let granted = match granted {
        None => "Not reported".into(),
        Some([]) => "None".into(),
        Some(scopes) => names(scopes),
    };
    let mut details = vec![PanelDetail::new("Granted scopes", granted)];
    if !available.is_empty() {
        details.push(PanelDetail::new(
            "Other scopes reported by the service",
            names(available),
        ));
    }
    details.push(PanelDetail::new("Missing a tool?", "Use Edit connection to request the scopes it needs. After signing in, enable the tool in Choose tools for this agent."));
    PanelSection::from_details("OAuth permissions", details)
}

/// The page of `shown`'s tools from `offset`, 30 at a time, each a toggle.
fn tools_panel(current: &SessionConfig, shown: &Shown<'_>, page: ToolsPage) -> CommandResult {
    let panel_id = page.panel.unwrap_or_else(uuid::Uuid::new_v4);
    let (id, status, names, tools) = (shown.id, shown.status, shown.names, &shown.tools);
    let offset = page.offset.min(tools.len().saturating_sub(1)) / 30 * 30;
    let navigation = |page, label| {
        choice(Action::Tools { id, page }.to_string(), label, "").with_setting(
            "",
            Role::Toolbar,
            "",
        )
    };
    let actions = tools
        .iter()
        .skip(offset)
        .take(30)
        .map(|tool| {
            let checked = names.contains(&tool.name);
            let on = if checked { "on" } else { "off" };
            let toggle = Action::Toggle {
                id,
                tool: &tool.name,
                page: ToolsPage {
                    offset,
                    panel: Some(panel_id),
                },
            };
            choice(
                toggle.to_string(),
                format!("[{on}] {}", tool.name),
                tool.description.chars().take(120).collect::<String>(),
            )
            .with_setting_switch("Tools", checked)
        })
        .chain((offset > 0).then(|| navigation(offset.saturating_sub(30), "Previous page")))
        .chain((offset + 30 < tools.len()).then(|| navigation(offset + 30, "Next page")))
        .chain(std::iter::once(
            choice(Action::Show(id).to_string(), "Back to server", "").with_setting(
                "",
                Role::Back,
                "",
            ),
        ))
        .collect();
    let mut spec = PanelSpec::new(
        panel_id.to_string(),
        "mcp",
        format!("MCP tools · {}", shown.label),
        format!(
            "{status} · {} available tools · {} selected for {}. Select an entry to toggle it.",
            tools.len(),
            names.len(),
            current.agent
        ),
    )
    .with_actions(actions)
    .with_dismiss(Action::Close.to_string());
    if tools.is_empty() {
        let help = if shown.live.is_some() {
            "This server has no tools available for this agent. Check the server configuration, then reconnect to refresh its tools."
        } else {
            "Return to the server and connect it to see which tools you can enable for this agent."
        };
        spec = spec.with_empty_state("No MCP tools available", help);
    }
    if page.panel.is_some() {
        CommandResult::Events(vec![Event::PanelUpdated {
            conversation: current.room.as_str().into(),
            panel: spec,
        }])
    } else {
        show(current, spec)
    }
}

/// How `transport` reaches its server, and where its variables or headers
/// come from. `process` is the running server's, if it has one.
fn transport_details(
    transport: &Transport,
    process: Option<u32>,
) -> (String, Option<PanelSection>) {
    match transport {
        Transport::Stdio {
            program,
            args,
            environment,
        } => {
            let process = process.map_or_else(|| "none".into(), |pid| pid.to_string());
            let command = super::forms::command_line(program, args)
                .unwrap_or_else(|| format!("{program} {args:?}"));
            (
                format!(
                    "Transport: stdio\nProcess: {process}\nCommand: {command}\nWorking directory: project workspace"
                ),
                variables::section("Environment variables", environment),
            )
        }
        Transport::Http {
            url,
            bearer_env,
            auth,
            headers,
        } => {
            use super::config::HttpAuth;
            let method = match auth {
                HttpAuth::OAuth2 { .. } => "OAuth 2.0 · browser sign-in".to_owned(),
                HttpAuth::Basic { username, .. } => format!("Basic · {username}"),
                HttpAuth::ApiKey { header, .. } => format!("API key · {header}"),
                HttpAuth::None if bearer_env.is_some() => "Bearer token".into(),
                HttpAuth::None if variables::authorizes(headers) => "Authorization header".into(),
                HttpAuth::None => "None".into(),
            };
            (
                format!("Transport: Streamable HTTP\nEndpoint: {url}\nAuthentication: {method}"),
                variables::section("Additional headers", headers),
            )
        }
    }
}

/// The text of `config`'s panel: its connection, its tools and those the
/// current agent selected.
fn server_body(agent_name: &str, config: &Server, shown: &Shown<'_>) -> Vec<PanelSection> {
    let (status, names, tools) = (shown.status, shown.names, &shown.tools);
    let process = shown.live.and_then(|s| s.process_id());
    let (connection_details, values) = transport_details(&config.transport, process);
    let connection = PanelSection::new(
        "Connection",
        format!(
            "Status: {status}\n{connection_details}\nConnection timeout: {} seconds",
            config.timeout_seconds
        ),
    );
    let access = PanelSection::new(
        "Tool access",
        format!(
            "Available tools: {}\nSelected for {}: {}\n\nAsk requests approval for each call. Plan blocks MCP calls. Yolo runs selected tools.",
            tools.len(),
            agent_name,
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        ),
    );
    std::iter::once(connection)
        .chain(values)
        .chain([access])
        .collect()
}

/// The actions of a server's panel. `held`: the server stopped answering
/// but its connection still holds a process or a session.
fn server_actions(shown: &Shown<'_>, held: bool, attempted: bool, oauth: bool) -> Vec<Choice> {
    let id = shown.id;
    let live = shown.live.is_some();
    let mut actions = if live {
        vec![
            choice(
                Action::Tools { id, page: 0 }.to_string(),
                "Choose tools for this agent",
                "Inspect and enable individual tools",
            ),
            choice(
                Action::Enable(id).to_string(),
                "Enable all current tools for this agent",
                "Enable every tool currently listed by this server",
            ),
            choice(
                Action::Disconnect(id).to_string(),
                "Disconnect",
                "Close the connection and keep this server disconnected on project open",
            ),
        ]
    } else {
        vec![choice(
            Action::Connect(id).to_string(),
            "Connect",
            "Connect now and reconnect when this project opens",
        )]
    };
    actions.push(choice(
        Action::Edit(id).to_string(),
        "Edit connection",
        "Save to reconnect; existing tool selections are preserved",
    ));
    if !live && attempted {
        actions.insert(
            1,
            choice(
                Action::Disconnect(id).to_string(),
                if held {
                    "Release disconnected server"
                } else {
                    "Keep disconnected"
                },
                "Stop reconnecting to this server when the project opens",
            ),
        );
    }
    if !shown.names.is_empty() {
        actions.push(choice(
            Action::Disable(id).to_string(),
            "Disable all tools for this agent",
            "Keep the connection for other configured agents",
        ));
    }
    if oauth && !live && !held {
        actions.push(choice(
            Action::ForgetLogin(id).to_string(),
            "Forget sign-in",
            "Remove the saved authorization from this project. Connect again to choose an account.",
        ));
    }
    if !live {
        actions.push(
            choice(
                Action::Delete(id).to_string(),
                "Delete configuration…",
                "Requires removing selections from all agents first",
            )
            .with_setting("Remove server", Role::Destructive, ""),
        );
    }
    actions.push(
        choice(Action::Show(id).to_string(), "Refresh status", "").with_setting(
            "",
            Role::Toolbar,
            "",
        ),
    );
    actions.push(
        choice(Action::List.to_string(), "Back to servers", "").with_setting("", Role::Back, ""),
    );
    actions
}

pub(super) fn confirm_delete(
    state: &mut State,
    current: &SessionConfig,
    server: &Server,
) -> Result<CommandResult, String> {
    if state
        .store
        .agents()
        .iter()
        .any(|(a, _)| a.mcp.get(&server.id).is_some_and(|names| !names.is_empty()))
    {
        return Err("Disable this server's tools for every agent before deleting it".into());
    }
    let token = uuid::Uuid::new_v4().to_string();
    state.pending = Some(PendingUi::DeleteMcp {
        room: current.room.to_string(),
        token: token.clone(),
        id: server.id.clone(),
    });
    Ok(show(
        current,
        panel(
            format!("Delete MCP server {}?", server.name()),
            "Removes the saved connection configuration. The server itself is kept.".into(),
            vec![
                choice(
                    Action::ConfirmDelete {
                        id: &server.id,
                        token: &token,
                    }
                    .to_string(),
                    "Delete configuration",
                    "",
                ),
                choice(Action::List.to_string(), "Cancel", "").with_setting("", Role::Back, ""),
            ],
        ),
    ))
}
pub(super) fn delete(
    state: &mut State,
    current: &SessionConfig,
    id: &str,
    token: &str,
) -> Result<CommandResult, String> {
    let Some(PendingUi::DeleteMcp {
        room,
        token: expected,
        id: target,
    }) = &state.pending
    else {
        return Err("Reopen the delete confirmation".into());
    };
    if room != current.room.as_str() || token != expected || id != target {
        return Err("This deletion confirmation is stale".into());
    }
    state.reload_agents()?;
    state.store.remove_server(id)?;
    state.pending = None;
    Ok(CommandResult::Events(vec![Event::Notice {
        error: false,
        conversation: current.room.as_str().into(),
        text: "MCP server configuration removed".into(),
    }]))
}
