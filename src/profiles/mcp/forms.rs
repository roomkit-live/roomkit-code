//! Create or edit a saved MCP connection. Only Save starts a connection.
use super::super::*;
use super::oauth::Connector;
use super::{
    action::Action,
    config::{HttpAuth, Server, Transport},
    paste, variables,
};
use roomkit_tui::protocol::{Choice, Event, FieldKind, FormField, FormSpec, FormValues};
use roomkit_tui_engine::CommandResult;

/// The most fields a form holds.
const FORM_FIELDS: usize = 32;

pub(super) fn command_line(program: &str, args: &[String]) -> Option<String> {
    if program.is_empty() {
        return args.is_empty().then(String::new);
    }
    shlex::try_join(std::iter::once(program).chain(args.iter().map(String::as_str)))
        .ok()
        .filter(|line| line.len() <= 8192)
}

fn field(name: &str, label: &str, value: impl Into<String>, help: &str) -> FormField {
    let kind = if matches!(name, "command" | "args") {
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
        legacy: false,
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
        false,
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

/// The fields left for variables after `fields`, before the one that adds
/// others, the timeout and what to do on submit.
fn room_for_variables(fields: &[FormField]) -> usize {
    FORM_FIELDS.saturating_sub(fields.len() + 3)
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
                let room = room_for_variables(&fields);
                fields.extend(variables::fields(
                    "environment",
                    "environment variables",
                    environment,
                    room,
                ));
            } else {
                let line = command_line(program, args)
                    .ok_or("Use advanced settings for these arguments")?;
                fields.push(field("command", "Launch command or JSON configuration", line,
                    "Paste it from the setup guide. A command runs without a shell; quotes group arguments.",));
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
                "Endpoint URL or JSON configuration",
                url,
                "Paste the Streamable HTTP URL or the configuration from the setup guide.",
            ));
            fields.extend(authentication(auth, bearer_env));
            if advanced {
                let room = room_for_variables(&fields);
                fields.extend(variables::fields("headers", "headers", headers, room));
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
    if let Some(example) = paste::examples(&draft.transport).next() {
        point_out(example, &mut fields);
    }
    Ok(fields)
}

/// Tells in the field that holds it that `example` is still to replace.
fn point_out(example: &str, fields: &mut [FormField]) {
    let example: String = example.chars().take(120).collect();
    let holder = |field: &&mut FormField| matches!(field.name.as_str(), "args" | "url");
    if let Some(field) = fields.iter_mut().find(holder) {
        field.label.push_str(" · example to replace");
        field.help = format!(
            "Replace {example}, or save again to keep it. {}",
            field.help
        );
    }
}

fn editor(
    state: &mut State,
    current: &SessionConfig,
    existing: Option<String>,
    draft: Server,
    advanced: bool,
    kept: bool,
) -> Result<CommandResult, String> {
    let http = draft.transport.is_http();
    let fields = editor_fields(&draft, advanced)?;
    let incomplete = variables::any_missing(draft.transport.values());
    let token = uuid::Uuid::new_v4().to_string();
    state.pending = Some(PendingUi::McpForm {
        room: current.room.to_string(),
        form: token.clone(),
        id: existing,
        draft: Box::new(draft),
        advanced,
    });
    let transport = if http { "HTTP" } else { "stdio" };
    let purpose = if incomplete {
        "fill in the missing values, then save to connect"
    } else if kept {
        "check the values kept, then save to connect"
    } else {
        "save to connect and enable tools"
    };
    let title = format!("MCP {transport} server · {purpose}");
    let mut form =
        FormSpec::new(token, "mcp", title, fields).with_dismiss(Action::Close.to_string());
    // A terminal lists every field and its value only without a description.
    if !advanced {
        form = form.with_description(if http {
            "Connect a remote MCP server and choose its tools."
        } else {
            "Saving starts this program in your workspace and connects its tools to this agent."
        });
    }
    Ok(CommandResult::Events(vec![Event::Form {
        conversation: current.room.as_str().into(),
        form,
    }]))
}

pub(super) enum Submission {
    Edit(CommandResult),
    Connect(Box<Server>, Connector),
}

/// The authentication a form chose, and the host variable of its bearer token.
fn chosen_authentication(values: &FormValues) -> Result<(HttpAuth, Option<String>), String> {
    let value = |name: &str| values.get(name).unwrap_or("").trim();
    let auth = match value("auth") {
        "oauth2" => HttpAuth::OAuth2 {
            client_id: value("client_id").into(),
            secret_env: value("secret_env").into(),
            scopes: value("scopes").into(),
            callback_port: match value("callback_port") {
                "" => 0,
                port => port
                    .parse()
                    .map_err(|_| "Enter a callback port between 1 and 65535")?,
            },
        },
        "api_key" => HttpAuth::ApiKey {
            header: value("key_header").into(),
            variable: value("key_variable").into(),
        },
        "basic" => HttpAuth::Basic {
            username: value("username").into(),
            password_env: value("password_env").into(),
        },
        "bearer" => return Ok((HttpAuth::None, Some(value("bearer_env").into()))),
        "none" => HttpAuth::None,
        _ => return Err("Select an HTTP authentication method".into()),
    };
    Ok((auth, None))
}

/// Replaces `draft` with the configuration `pasted` in its form. The
/// authentication chosen beside it applies unless the paste carries its own.
/// Whether values the draft had stay with it.
fn update_from_paste(
    draft: &mut Server,
    pasted: paste::Pasted,
    values: &FormValues,
) -> Result<bool, String> {
    let authorizes = pasted.authorizes();
    let kept = pasted.apply(draft);
    if let Transport::Http {
        bearer_env, auth, ..
    } = &mut draft.transport
        && values.get("auth").is_some()
        && !authorizes
    {
        (*auth, *bearer_env) = chosen_authentication(values)?;
    }
    Ok(kept)
}

/// Applies a submitted form to `draft`. Whether a configuration pasted in it
/// kept values the draft had.
fn update_draft(draft: &mut Server, values: &FormValues, advanced: bool) -> Result<bool, String> {
    let value = |name: &str| values.get(name).unwrap_or("");
    draft.label = value("label").trim().to_owned();
    if let Some(t) = values.get("timeout") {
        draft.timeout_seconds = t.trim().parse().map_err(|_| "Invalid connection timeout")?;
    }
    let (source, key) = if draft.transport.is_http() {
        ("url", "headers")
    } else {
        ("command", "environment")
    };
    if advanced {
        variables::update(key, draft.transport.values_mut(), values)?;
    }
    if let Some(pasted) = paste::parse(value(source)) {
        return update_from_paste(draft, pasted?, values);
    }
    match &mut draft.transport {
        Transport::Stdio { program, args, .. } => {
            if advanced {
                *program = value("program").to_owned();
                *args = serde_json::from_str(value("args"))
                    .map_err(|_| "Arguments must be a JSON array of strings")?;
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
            ..
        } => {
            *url = value("url").trim().into();
            (*auth, *bearer_env) = chosen_authentication(values)?;
        }
    }
    Ok(false)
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
    let before = &draft.transport;
    let mut draft = (**draft).clone();
    let value = |name: &str| values.get(name).unwrap_or("");
    let kept = update_draft(&mut draft, values, *advanced)?;
    // The advanced form has a field for what a setup guide leaves to fill in,
    // and for each value a paste kept, before the server receives it.
    let review = kept || (!*advanced && paste::needs_review(&draft.transport, before));
    let page = match value("next") {
        "advanced" => Some(true),
        "simple" => Some(false),
        "save" | "" => review.then_some(true),
        _ => return Err("Unknown MCP form action".into()),
    };
    if let Some(advanced) = page {
        return editor(state, current, existing, draft, advanced, kept).map(Submission::Edit);
    }
    if draft.label.is_empty() {
        return Err("Enter a name for this MCP server".into());
    }
    draft.id = existing.unwrap_or_else(|| state.store.servers().unused_id(&draft.label));
    draft.validate()?;
    draft.check_credential_transport()?;
    // Another command may know a later MCP revision.
    draft.legacy = false;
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
            legacy: false,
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

    #[test]
    fn an_example_to_replace_is_told_in_its_field() -> Result<(), String> {
        let transport = Transport::Stdio {
            program: "npx".into(),
            args: vec!["files-mcp".into(), "/path/to/folder".into()],
            environment: Default::default(),
        };
        let draft = Server {
            id: String::new(),
            label: "Files".into(),
            reconnect_on_start: None,
            legacy: false,
            transport,
            timeout_seconds: 30,
        };
        let fields = editor_fields(&draft, true)?;
        let args = fields.iter().find(|f| f.name == "args");
        let args = args.ok_or("Missing arguments")?;
        assert!(args.label.ends_with("example to replace"));
        assert!(args.help.starts_with("Replace /path/to/folder"));
        Ok(())
    }

    /// Review finding: pasting an address over a server emptied its headers,
    /// and with them the credential saved there.
    #[test]
    fn a_paste_keeps_the_values_it_does_not_mention() -> Result<(), String> {
        let saved = |value: &str| variables::Source::Saved {
            value: value.into(),
        };
        let mut draft = Server {
            id: "remote".into(),
            label: "Remote".into(),
            reconnect_on_start: None,
            legacy: false,
            transport: Transport::Http {
                url: "https://old.example/mcp".into(),
                bearer_env: None,
                auth: HttpAuth::None,
                headers: [
                    ("Authorization".into(), saved("Bearer fixture")),
                    ("X-Region".into(), saved("eu")),
                ]
                .into(),
            },
            timeout_seconds: 30,
        };
        let mut paste = |url: &str, edits: &[(&str, &str)], advanced| {
            let mut values: FormValues = edits.iter().copied().collect();
            values.insert("auth", "none");
            values.insert("url", url);
            if !update_draft(&mut draft, &values, advanced)? {
                return Err("The values kept must be checked".into());
            }
            draft.transport.validate()?;
            let Transport::Http { headers, .. } = &draft.transport else {
                return Err("Expected HTTP".into());
            };
            Ok::<_, String>(headers.clone())
        };
        let kept = paste(r#"{"url":"https://new.example/mcp"}"#, &[], false)?;
        assert_eq!(kept.len(), 2);
        // What the same form edits beside the paste applies too.
        let edits = [("headers-1", "us"), ("headers", "X-Team=a")];
        let edited = paste(r#"{"url":"https://new.example/mcp"}"#, &edits, true)?;
        assert!(edited["X-Region"] == saved("us") && edited["X-Team"] == saved("a"));
        // Header names have no case, and a new credential replaces the old one.
        let replaced = paste(
            r#"{"url":"https://new.example/mcp","headers":{"x-region":"ca","authorization":"Bearer ${PATH}"}}"#,
            &[],
            false,
        )?;
        assert!(replaced["x-region"] == saved("ca") && replaced.len() == 2);
        Ok(())
    }
}
