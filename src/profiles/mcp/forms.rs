//! Create or edit a saved MCP connection. Only Save starts a connection.
use super::super::*;
use super::oauth::Connector;
use super::{
    action::Action,
    config::{HttpAuth, Server, Transport},
};
use roomkit_tui::protocol::{Choice, Event, FieldKind, FormField, FormSpec, FormValues};
use roomkit_tui_engine::CommandResult;

pub(super) fn command_line(program: &str, args: &[String]) -> Option<String> {
    if program.is_empty() {
        return args.is_empty().then(String::new);
    }
    shlex::try_join(std::iter::once(program).chain(args.iter().map(String::as_str)))
        .ok()
        .filter(|line| line.len() <= 8192)
}

fn field(name: &str, label: &str, value: impl Into<String>, help: &str) -> FormField {
    let kind = if matches!(name, "command" | "args" | "headers" | "environment") {
        FieldKind::Multiline
    } else {
        FieldKind::Text
    };
    FormField::new(name, label, kind)
        .with_help(help)
        .with_value(value)
}

pub(super) fn form(
    state: &mut State,
    current: &SessionConfig,
    server: Option<&Server>,
    http: bool,
) -> Result<CommandResult, String> {
    let draft = server.cloned().unwrap_or_else(|| Server {
        id: String::new(),
        label: String::new(),
        reconnect_on_start: None,
        transport: Transport::empty(http),
        timeout_seconds: 30,
    });
    let advanced = matches!(&draft.transport, Transport::Stdio{program,args,..} if command_line(program,args).is_none());
    editor(
        state,
        current,
        server.map(|s| s.id.clone()),
        draft,
        advanced,
    )
}

fn authentication(auth: &HttpAuth, bearer: &Option<String>) -> Vec<FormField> {
    let choices = [
        ("none", "No authentication"),
        ("oauth2", "OAuth 2.0 · sign in with browser"),
        ("bearer", "Bearer token"),
        ("basic", "Basic · username and password"),
        ("api_key", "API key · HTTP header"),
    ]
    .into_iter()
    .map(|(id, label)| Choice::new(id, label))
    .collect();
    let (user, password) = match auth {
        HttpAuth::Basic {
            username,
            password_env,
        } => (username.as_str(), password_env.as_str()),
        _ => ("", ""),
    };
    let (client, secret, scopes, port) = match auth {
        HttpAuth::OAuth2 {
            client_id,
            secret_env,
            scopes,
            callback_port,
        } => (
            client_id.as_str(),
            secret_env.as_str(),
            scopes.as_str(),
            *callback_port,
        ),
        _ => ("", "", "", 0),
    };
    let (header, key) = match auth {
        HttpAuth::ApiKey { header, variable } => (header.as_str(), variable.as_str()),
        _ => ("X-API-Key", ""),
    };
    let port = if port == 0 {
        String::new()
    } else {
        port.to_string()
    };
    vec![
        FormField::new("auth", "Authentication", FieldKind::Choice { choices }).with_value(auth.mode(bearer)),
        field(
            "client_id", "Client ID (optional)", client,
            "Leave empty for automatic registration. Enter a registered client ID if the service requires one.",
        ).when_choice("auth", "oauth2"),
        field(
            "secret_env", "Client secret environment variable (optional)", secret,
            "For a registered client that requires a secret, enter the host variable name.",
        ).when_choice("auth", "oauth2"),
        field(
            "scopes", "Scopes (optional)", scopes,
            "Separate scopes with spaces. Leave empty for initial access, which may be read-only. Changing scopes asks you to sign in again.",
        ).when_choice("auth", "oauth2"),
        field(
            "callback_port", "Callback port (optional)", port,
            "For a registered desktop client use http://127.0.0.1:PORT/callback. Leave empty for an available port.",
        ).when_choice("auth", "oauth2"),
        field(
            "username", "Username", user,
            "Username supplied by the server.",
        ).when_choice("auth", "basic"),
        field(
            "password_env", "Password environment variable", password,
            "Host variable containing the password.",
        ).when_choice("auth", "basic"),
        field(
            "bearer_env", "Token environment variable", bearer.as_deref().unwrap_or_default(),
            "Host variable containing the bearer token.",
        ).when_choice("auth", "bearer"),
        field(
            "key_header", "Header name", header,
            "Header expected by the service, for example X-API-Key.",
        ).when_choice("auth", "api_key"),
        field(
            "key_variable", "API key environment variable", key,
            "Host variable containing the API key.",
        ).when_choice("auth", "api_key"),
    ]
}

fn editor_fields(draft: &Server, advanced: bool) -> Result<Vec<FormField>, String> {
    let mut fields = vec![field(
        "label",
        "Server name",
        draft.name(),
        "A name you will recognize in the server list.",
    )];
    let http = draft.transport.is_http();
    match &draft.transport {
        Transport::Stdio {
            program,
            args,
            environment,
        } => {
            if advanced {
                fields.push(field(
                    "program",
                    "Program",
                    program,
                    "Executable name or full path.",
                ));
                fields.push(field(
                    "args",
                    "Arguments · JSON array",
                    serde_json::to_string(args).map_err(|_| "Invalid arguments")?,
                    "One JSON string per argument.",
                ));
                let environment =
                    serde_json::to_string(environment).map_err(|_| "Invalid environment")?;
                fields.push(field("environment", "Environment variables", environment,
                    r#"Map a child variable to a host variable, for example {"API_KEY":"MY_SERVICE_KEY"}."#,));
            } else {
                let line = command_line(program, args)
                    .ok_or("Use advanced settings for these arguments")?;
                fields.push(field("command", "Launch command", line,
                    "Paste the command from the server’s setup guide. Quotes group arguments. RoomKit runs the program directly.",));
            }
        }
        Transport::Http {
            url,
            bearer_env,
            auth,
            headers,
        } => {
            fields.push(field(
                "url",
                "Endpoint URL",
                url,
                "The server’s Streamable HTTP URL.",
            ));
            fields.extend(authentication(auth, bearer_env));
            if advanced {
                fields.push(field(
                    "headers",
                    "Custom headers",
                    serde_json::to_string(headers).map_err(|_| "Invalid headers")?,
                    "Map header names to host environment variable names.",
                ));
            }
        }
    }
    if advanced {
        fields.push(field(
            "timeout",
            "Connection timeout (seconds)",
            draft.timeout_seconds.to_string(),
            "Time allowed for the handshake and tool discovery (1–120).",
        ));
    }
    {
        let (mode, label) = if advanced {
            (
                "simple",
                if http {
                    "Basic settings"
                } else {
                    "Use a single command"
                },
            )
        } else {
            ("advanced", "Advanced settings")
        };
        fields.push(
            FormField::new(
                "next",
                "On submit",
                FieldKind::Choice {
                    choices: vec![
                        Choice::new("save", "Save and connect"),
                        Choice::new(mode, label),
                    ],
                },
            )
            .with_value("save"),
        );
    }
    Ok(fields)
}

fn editor(
    state: &mut State,
    current: &SessionConfig,
    existing: Option<String>,
    draft: Server,
    advanced: bool,
) -> Result<CommandResult, String> {
    let http = draft.transport.is_http();
    let fields = editor_fields(&draft, advanced)?;
    let token = uuid::Uuid::new_v4().to_string();
    state.pending = Some(PendingUi::McpForm {
        room: current.room.to_string(),
        form: token.clone(),
        id: existing,
        draft: Box::new(draft),
        advanced,
    });
    let title = if http {
        "MCP HTTP server · save to connect and enable tools"
    } else {
        "MCP stdio server · save to connect and enable tools"
    };
    Ok(CommandResult::Events(vec![Event::Form {
        conversation: current.room.as_str().into(),
        form: FormSpec::new(token, "mcp", title, fields)
            .with_dismiss(Action::Close.to_string())
            .with_description(if http {
                "Connect a remote MCP server and choose its tools."
            } else {
                "Saving starts this program in your workspace and connects its tools to this agent."
            }),
    }]))
}

pub(super) enum Submission {
    Edit(CommandResult),
    Connect(Box<Server>, Connector),
}

fn update_draft(draft: &mut Server, values: &FormValues, advanced: bool) -> Result<(), String> {
    let value = |name: &str| values.get(name).unwrap_or("");
    draft.label = value("label").trim().to_owned();
    match &mut draft.transport {
        Transport::Stdio {
            program,
            args,
            environment,
        } => {
            if advanced {
                *program = value("program").to_owned();
                *args = serde_json::from_str(value("args"))
                    .map_err(|_| "Arguments must be a JSON array of strings")?;
                *environment = serde_json::from_str(value("environment")).map_err(
                    |_| "Environment references must be a JSON object of variable names",
                )?;
            } else {
                let words = shlex::split(value("command"))
                    .ok_or("The launch command has an unfinished quote or escape")?;
                let mut words = words.into_iter();
                *program = words.next().unwrap_or_default();
                *args = words.collect();
            }
        }
        Transport::Http {
            url,
            bearer_env,
            auth,
            headers,
        } => {
            *url = value("url").trim().into();
            *bearer_env = None;
            *auth = match value("auth") {
                "oauth2" => HttpAuth::OAuth2 {
                    client_id: value("client_id").trim().into(),
                    secret_env: value("secret_env").trim().into(),
                    scopes: value("scopes").trim().into(),
                    callback_port: match value("callback_port").trim() {
                        "" => 0,
                        port => port
                            .parse()
                            .map_err(|_| "Enter a callback port between 1 and 65535")?,
                    },
                },
                "api_key" => HttpAuth::ApiKey {
                    header: value("key_header").trim().into(),
                    variable: value("key_variable").trim().into(),
                },
                "basic" => HttpAuth::Basic {
                    username: value("username").trim().into(),
                    password_env: value("password_env").trim().into(),
                },
                "bearer" => {
                    *bearer_env = Some(value("bearer_env").trim().into());
                    HttpAuth::None
                }
                "none" => HttpAuth::None,
                _ => return Err("Select an HTTP authentication method".into()),
            };
            if advanced {
                *headers = serde_json::from_str(value("headers"))
                    .map_err(|_| "Header references must be a JSON object of variable names")?;
            }
        }
    }
    if let Some(t) = values.get("timeout") {
        draft.timeout_seconds = t.trim().parse().map_err(|_| "Invalid connection timeout")?;
    }
    Ok(())
}

pub(super) fn submit(
    state: &mut State,
    current: &SessionConfig,
    form: &str,
    values: &FormValues,
    workspace: &std::path::Path,
) -> Result<Submission, String> {
    let Some(PendingUi::McpForm {
        room,
        form: expected,
        id,
        draft,
        advanced,
    }) = &state.pending
    else {
        return Err("Reopen /mcp before saving this form".into());
    };
    if room != current.room.as_str() || expected != form {
        return Err("This MCP form is stale".into());
    }
    let existing = id.clone();
    let mut draft = (**draft).clone();
    let value = |name: &str| values.get(name).unwrap_or("");
    update_draft(&mut draft, values, *advanced)?;
    {
        match value("next") {
            "advanced" | "simple" => {
                return editor(state, current, existing, draft, value("next") == "advanced")
                    .map(Submission::Edit);
            }
            "save" | "" => {}
            _ => return Err("Unknown MCP form action".into()),
        }
    }
    if draft.label.is_empty() {
        return Err("Enter a name for this MCP server".into());
    }
    draft.id = existing.unwrap_or_else(|| state.store.servers().unused_id(&draft.label));
    draft.validate()?;
    draft.check_credential_transport()?;
    let connector = Connector::new(&draft, workspace)?;
    state.store.save_server(draft.clone())?;
    state.pending = None;
    Ok(Submission::Connect(Box::new(draft), connector))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pasted_commands_round_trip_quoted_empty_and_literal_arguments() -> Result<(), String> {
        let mut draft = Server {
            id: "dice".into(),
            label: String::new(),
            reconnect_on_start: None,
            transport: Transport::empty(false),
            timeout_seconds: 30,
        };
        let mut values = FormValues::new();
        values.insert("command", r#"'/A path/tool' "a b" '' '$HOME' --flag"#);
        update_draft(&mut draft, &values, false)?;
        let Transport::Stdio { program, args, .. } = &draft.transport else {
            return Err("Expected stdio".into());
        };
        assert_eq!(program, "/A path/tool");
        assert_eq!(args, &["a b", "", "$HOME", "--flag"]);
        assert_eq!(
            shlex::split(&command_line(program, args).ok_or("Cannot encode command")?),
            shlex::split(values.get("command").unwrap_or_default())
        );
        values.insert("command", "tool 'unfinished");
        assert!(update_draft(&mut draft, &values, false).is_err());
        Ok(())
    }
}
