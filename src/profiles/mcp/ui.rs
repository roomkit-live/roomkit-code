use super::super::ui::choice;
use super::super::*;
use super::{
    Service,
    action::Action,
    config::{Server, Transport},
};
use roomkit_mcp::McpToolProvider;
use roomkit_tui::protocol::{
    Choice, Event, FieldKind, FormField, FormSpec, FormValues, PanelSection, PanelSpec,
    SettingRole as Role,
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
            "Connect a local process in this workspace",
        )
        .with_setting("", Role::Toolbar, ""),
        choice(
            Action::AddHttp.to_string(),
            "Add an HTTP server",
            "Connect a Streamable HTTP endpoint",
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
                id,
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
    status: &'a str,
    live: Option<&'a McpToolProvider>,
    tools: Vec<AiTool>,
    names: &'a [String],
}

/// The panel of server `config`: its tools from `offset` when
/// `tools_page`, its connection and actions otherwise.
pub(super) async fn detail(
    state: &State,
    current: &SessionConfig,
    runtime: &Service,
    config: &Server,
    offset: usize,
    tools_page: bool,
) -> Result<CommandResult, String> {
    let connections = runtime.connections.lock().await;
    let connection = connections.get(&config.id);
    let live = connection
        .and_then(|c| c.server.as_ref())
        .filter(|s| s.connected());
    let agent = state.store.agent(current.agent.as_str());
    let selected = agent.as_ref().and_then(|a| a.mcp.get(&config.id));
    let shown = Shown {
        id: &config.id,
        status: connection.map_or("Disconnected", |c| c.status()),
        live,
        tools: live
            .map(|s| available(runtime, &config.id, s))
            .unwrap_or_default(),
        names: selected.map_or(&[][..], Vec::as_slice),
    };
    if tools_page {
        return Ok(tools_panel(current, &shown, offset));
    }
    let body = server_body(current, config, &shown)?;
    // A server that stopped answering still holds what its connection opened.
    let held = live.is_none() && connection.is_some_and(|c| c.server.is_some());
    let actions = server_actions(&shown, held);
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
            format!("MCP · {}", shown.id),
            plain,
        )
        .with_actions(actions)
        .with_sections(body)
        .with_dismiss(Action::Close.to_string()),
    }]))
}

/// The page of `shown`'s tools from `offset`, 30 at a time, each a toggle.
fn tools_panel(current: &SessionConfig, shown: &Shown<'_>, offset: usize) -> CommandResult {
    let (id, status, names, tools) = (shown.id, shown.status, shown.names, &shown.tools);
    let offset = offset.min(tools.len().saturating_sub(1)) / 30 * 30;
    let page = |page, label| {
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
            let on = if names.contains(&tool.name) {
                "on"
            } else {
                "off"
            };
            let toggle = Action::Toggle {
                id,
                tool: &tool.name,
                page: offset,
            };
            choice(
                toggle.to_string(),
                format!("[{on}] {}", tool.name),
                tool.description.chars().take(120).collect::<String>(),
            )
            .with_setting(
                "Tools",
                Role::Row,
                if on == "on" { "Enabled" } else { "Disabled" },
            )
        })
        .chain((offset > 0).then(|| page(offset.saturating_sub(30), "Previous page")))
        .chain((offset + 30 < tools.len()).then(|| page(offset + 30, "Next page")))
        .chain(std::iter::once(
            choice(Action::Show(id).to_string(), "Back to server", "").with_setting(
                "",
                Role::Back,
                "",
            ),
        ))
        .collect();
    let mut spec = panel(
        format!("MCP tools · {id}"),
        format!(
            "{status} · {} available tools · {} selected for {}. Select an entry to toggle it. At most 64 MCP tools per agent.",
            tools.len(),
            names.len(),
            current.agent
        ),
        actions,
    );
    if tools.is_empty() {
        let help = if shown.live.is_some() {
            "This server has no tools available for this agent. Check the server configuration, then reconnect to refresh its tools."
        } else {
            "Return to the server and connect it to see which tools you can enable for this agent."
        };
        spec = spec.with_empty_state("No MCP tools available", help);
    }
    show(current, spec)
}

/// The text of `config`'s panel: its connection, its tools and those the
/// current agent selected.
fn server_body(
    current: &SessionConfig,
    config: &Server,
    shown: &Shown<'_>,
) -> Result<Vec<PanelSection>, String> {
    let (id, status, names, tools) = (shown.id, shown.status, shown.names, &shown.tools);
    let process = shown
        .live
        .and_then(|s| s.process_id())
        .map_or_else(|| "none".into(), |pid| pid.to_string());
    let connection_details = match &config.transport {
        Transport::Stdio {
            program,
            args,
            environment,
        } => format!(
            "Transport: stdio\nProcess: {process}\nProgram: {program}\nArguments (JSON): {}\nEnvironment references (child → host): {}\nWorking directory: project workspace",
            serde_json::to_string(args).map_err(|_| "Invalid arguments")?,
            serde_json::to_string(environment).map_err(|_| "Invalid environment")?
        ),
        Transport::Http {
            url,
            bearer_env,
            headers,
        } => format!(
            "Transport: Streamable HTTP\nEndpoint: {url}\nBearer token environment: {}\nHeader references (header → host variable): {}",
            bearer_env.as_deref().unwrap_or("none"),
            serde_json::to_string(headers).map_err(|_| "Invalid headers")?
        ),
    };
    Ok(vec![
        PanelSection::new(
            "Connection",
            format!(
                "Status: {status}\n{connection_details}\nConnection timeout: {} seconds",
                config.timeout_seconds
            ),
        ),
        PanelSection::new(
            "Tool access",
            format!(
                "Available tools: {}\nSelected for {}: {}\n\nTools use mcp__{id}__<tool>. Ask requests approval for each call. Plan blocks MCP calls. Yolo runs selected tools.",
                tools.len(),
                current.agent,
                if names.is_empty() {
                    "none".into()
                } else {
                    names.join(", ")
                }
            ),
        ),
    ])
}

/// The actions of a server's panel. `held`: the server stopped answering
/// but its connection still holds a process or a session.
fn server_actions(shown: &Shown<'_>, held: bool) -> Vec<Choice> {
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
                "Snapshots the discovered names; maximum 64 across all servers",
            ),
            choice(
                Action::Disconnect(id).to_string(),
                "Disconnect",
                "Close the connection and release its process or HTTP session",
            ),
        ]
    } else {
        vec![choice(
            Action::Connect(id).to_string(),
            "Connect",
            "Connect and discover available tools · Esc cancels",
        )]
    };
    actions.push(choice(
        Action::Edit(id).to_string(),
        "Edit connection",
        "Save to reconnect; existing tool selections are preserved",
    ));
    if held {
        actions.insert(
            1,
            choice(
                Action::Disconnect(id).to_string(),
                "Release disconnected server",
                "Release connection resources before editing or deleting",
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

fn field(name: &str, label: &str, value: String, help: &str) -> FormField {
    let kind = if matches!(name, "args" | "headers" | "environment") {
        FieldKind::Multiline
    } else {
        FieldKind::Text
    };
    FormField::new(name, label, kind)
        .with_help(help)
        .with_value(value)
        .required()
}
pub(super) fn form(
    state: &mut State,
    current: &SessionConfig,
    server: Option<&Server>,
    http: bool,
) -> Result<CommandResult, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let default = Server {
        id: String::new(),
        transport: Transport::empty(http),
        timeout_seconds: 30,
    };
    let config = server.unwrap_or(&default);
    let mut fields = vec![field(
        "id",
        "Server ID",
        config.id.clone(),
        "1–24 letters, digits or hyphens; cannot rename an existing server",
    )];
    match &config.transport {
        Transport::Stdio { program, args, environment } => fields.extend([
            field(
                "program", "Program", program.clone(),
                "Executable path or PATH name, for example uvx or npx; no shell parsing",
            ),
            field(
                "args", "Arguments · JSON array",
                serde_json::to_string(args).map_err(|_| "Invalid arguments")?,
                "For example [\"-y\",\"my-mcp-server\"]; keep secrets in environment variables",
            ),
            field(
                "environment", "Environment references · JSON object",
                serde_json::to_string(environment).map_err(|_| "Invalid environment")?,
                "For example {\"API_KEY\":\"MY_SERVICE_KEY\"}; values are host variable NAMES, not secrets",
            ),
        ]),
        Transport::Http { url, bearer_env, headers } => {
            fields.push(field(
                "url", "Endpoint URL", url.clone(),
                "Full Streamable HTTP endpoint, for example https://mcp.example.com/mcp; no URL credentials",
            ));
            let mut bearer = field(
                "bearer_env", "Bearer token · environment variable", bearer_env.clone().unwrap_or_default(),
                "Optional variable NAME, for example MY_MCP_TOKEN; the app adds Bearer automatically",
            );
            bearer.required = false;
            fields.push(bearer);
            fields.push(field(
                "headers", "Header references · JSON object",
                serde_json::to_string(headers).map_err(|_| "Invalid headers")?,
                "Optional headers, e.g. {\"X-API-Key\":\"MY_MCP_KEY\"}; use {} for none; values are variable NAMES",
            ));
        }
    }
    fields.push(field(
        "timeout",
        "Connection timeout · seconds",
        config.timeout_seconds.to_string(),
        "1–120; covers handshake and discovery; Esc interrupts",
    ));
    state.pending = Some(PendingUi::McpForm {
        room: current.room.to_string(),
        form: id.clone(),
        id: server.map(|s| s.id.clone()),
        http,
    });
    Ok(CommandResult::Events(vec![Event::Form {
        conversation: current.room.as_str().into(),
        form: FormSpec::new(
            id,
            "mcp",
            if http {
                "MCP HTTP server · save to connect and enable tools"
            } else {
                "MCP stdio server · save to connect and enable tools"
            },
            fields,
        ).with_dismiss(Action::Close.to_string()).with_description("Saving connects the server. For a new connection, discovered tools are enabled for this agent. Local processes run in this workspace with your user permissions."),
    }]))
}

pub(super) fn save(
    state: &mut State,
    current: &SessionConfig,
    form: &str,
    values: &FormValues,
    workspace: &std::path::Path,
) -> Result<(Server, McpToolProvider), String> {
    let Some(PendingUi::McpForm {
        room,
        form: expected,
        id,
        http,
    }) = &state.pending
    else {
        return Err("Reopen /mcp before saving this form".into());
    };
    if room != current.room.as_str() || expected != form {
        return Err("This MCP form is stale".into());
    }
    let value = |name: &str| values.get(name).unwrap_or("");
    let server = Server {
        id: value("id").trim().into(),
        transport: if *http {
            Transport::Http {
                url: value("url").trim().into(),
                bearer_env: (!value("bearer_env").trim().is_empty())
                    .then(|| value("bearer_env").trim().into()),
                headers: serde_json::from_str(value("headers")).map_err(
                    |_| "Header references must be a JSON object of string variable names",
                )?,
            }
        } else {
            Transport::Stdio {
                program: value("program").trim().into(),
                args: serde_json::from_str(value("args"))
                    .map_err(|_| "Arguments must be a JSON array of strings")?,
                environment: serde_json::from_str(value("environment")).map_err(
                    |_| "Environment references must be a JSON object of string variable names",
                )?,
            }
        },
        timeout_seconds: value("timeout")
            .trim()
            .parse()
            .map_err(|_| "Invalid connection timeout")?,
    };
    server.validate()?;
    server.check_credential_transport()?;
    if id.as_ref().is_some_and(|id| id != &server.id) {
        return Err("An existing server ID cannot be renamed".into());
    }
    if id.is_none() && state.store.servers().servers.contains_key(&server.id) {
        return Err("This MCP server ID already exists".into());
    }
    // Resolve credentials before saving: invalid fields leave both the form and
    // any live connection intact. Network work starts after command admission.
    let connector = server.connection(workspace)?;
    state.store.save_server(server.clone())?;
    state.pending = None;
    Ok((server, connector))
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
            format!("Delete MCP server {}?", server.id),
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
