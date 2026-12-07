//! Reads the JSON configuration a server's setup guide publishes for MCP
//! clients, pasted in place of a launch command or an address.
use super::config::{HttpAuth, Server, Transport};
use super::variables::{self, Source, Values, is_example};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;
use std::collections::BTreeMap;

const SHAPE: &str = "The JSON configuration needs a command with its args and env, or a url with its headers, all written as strings";

/// One server as published. What only tunes another client, such as
/// `disabled` or `autoApprove`, is ignored: a paste grants no permission.
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: Option<String>,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(alias = "serverUrl", alias = "httpUrl")]
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    cwd: Option<IgnoredAny>,
    #[serde(rename = "envFile")]
    env_file: Option<IgnoredAny>,
}

/// A server read from a paste, with the name it was published under or the
/// one its package suggests; empty without either.
pub(super) struct Pasted {
    name: String,
    transport: Transport,
}

/// The server `text` configures; none when `text` is not JSON, as a launch
/// command or an address.
pub(super) fn parse(text: &str) -> Option<Result<Pasted, String>> {
    let text = text.trim().trim_end_matches(',');
    if text.starts_with('{') {
        // The parser's own message may quote a secret.
        let json = serde_json::from_str(text).map_err(|error| {
            format!(
                "The JSON configuration is invalid at line {}, column {}",
                error.line(),
                error.column()
            )
        });
        return Some(json.and_then(server));
    }
    // `"name": { … }` copied from inside a file. Anything else between quotes
    // is a program.
    let fragment = text.starts_with('"').then(|| format!("{{{text}}}"))?;
    serde_json::from_str(&fragment).ok().map(server)
}

fn server(mut value: Value) -> Result<Pasted, String> {
    for wrapper in ["mcp", "mcpServers", "servers"] {
        let inner = value.get_mut(wrapper).filter(|inner| inner.is_object());
        if let Some(inner) = inner.map(Value::take) {
            value = inner;
        }
    }
    let direct = ["command", "url", "serverUrl", "httpUrl"]
        .iter()
        .any(|key| value.get(key).is_some_and(Value::is_string));
    let (name, value) = if direct {
        (String::new(), value)
    } else {
        only_server(value)?
    };
    let entry: Entry = serde_json::from_value(value).map_err(|_| SHAPE)?;
    let suggested = entry.suggested_name();
    Ok(Pasted {
        transport: entry.transport()?,
        name: if name.is_empty() { suggested } else { name },
    })
}

/// The one server of a map from names to servers.
fn only_server(value: Value) -> Result<(String, Value), String> {
    let Value::Object(mut servers) = value else {
        return Err(SHAPE.into());
    };
    servers.retain(|_, server| server.is_object());
    if servers.len() > 1 {
        return Err(format!(
            "This configuration has {} servers. Paste one at a time",
            servers.len()
        ));
    }
    servers.into_iter().next().ok_or_else(|| SHAPE.into())
}

impl Entry {
    /// `spotify-mcp` for `git+https://example.org/me/spotify-mcp@1.2`: the
    /// first argument that names an MCP package, or the host of an address.
    fn suggested_name(&self) -> String {
        if let Some(url) = &self.url {
            let url = url::Url::parse(url).ok();
            return url
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default();
        }
        self.args
            .iter()
            .chain(&self.command)
            .filter(|word| !word.starts_with('-'))
            .filter_map(|word| word.trim_end_matches('/').rsplit(['/', '\\']).next())
            .filter_map(|file| file.split(['@', '=', '.']).next())
            .find(|name| {
                (name.contains("mcp") || name.contains("server"))
                    && !matches!(*name, "mcp" | "server")
                    && name.len() <= 80
            })
            .unwrap_or_default()
            .to_owned()
    }

    fn transport(self) -> Result<Transport, String> {
        if self.cwd.is_some() {
            return Err(
                "RoomKit runs servers in the project workspace. Remove cwd from the configuration"
                    .into(),
            );
        }
        if self.env_file.is_some() {
            return Err(
                "Remove envFile from the configuration and add its variables in Advanced settings"
                    .into(),
            );
        }
        if self.kind.as_deref() == Some("sse") {
            return Err(
                "This server uses the older SSE transport. Use its Streamable HTTP address".into(),
            );
        }
        match (self.command, self.url) {
            (Some(program), None) => Ok(Transport::Stdio {
                program,
                args: self.args,
                environment: published(self.env)?,
            }),
            (None, Some(url)) => {
                let mut headers = self.headers;
                let mut bearer_env = None;
                headers.retain(|name, text| {
                    let host = host_bearer(name, text);
                    let kept = host.is_none();
                    bearer_env = bearer_env.take().or(host);
                    kept
                });
                Ok(Transport::Http {
                    url,
                    bearer_env,
                    auth: HttpAuth::None,
                    headers: published(headers)?,
                })
            }
            _ => Err(SHAPE.into()),
        }
    }
}

fn published(values: BTreeMap<String, String>) -> Result<Values, String> {
    values
        .into_iter()
        .map(|(name, text)| {
            variables::check_name(&name)?;
            Source::published(&name, &text).map(|source| (name, source))
        })
        .collect()
}

/// The host variable of `Authorization: Bearer ${TOKEN}`, which the Bearer
/// authentication already reads.
fn host_bearer(name: &str, text: &str) -> Option<String> {
    if !name.eq_ignore_ascii_case("authorization") {
        return None;
    }
    match Source::written(name, text.strip_prefix("Bearer ")?.trim()) {
        Ok(Source::Host(host)) => Some(host),
        _ => None,
    }
}

impl Pasted {
    /// Whether the paste brings its own authorization.
    pub(super) fn authorizes(&self) -> bool {
        match &self.transport {
            Transport::Stdio { .. } => false,
            Transport::Http {
                bearer_env,
                headers,
                ..
            } => bearer_env.is_some() || variables::authorizes(headers),
        }
    }

    /// Replaces how `draft` is reached. The values the draft has stay, unless
    /// the paste gives others: a newer version of a configuration forgets no
    /// credential. Whether any stayed: the paste may be for another service,
    /// which must not receive them unseen.
    pub(super) fn apply(mut self, draft: &mut Server) -> bool {
        let authorizes = self.authorizes();
        let kept = match (&mut self.transport, &draft.transport) {
            (
                Transport::Stdio { environment, .. },
                Transport::Stdio {
                    environment: current,
                    ..
                },
            ) => variables::complete(environment, current, str::eq),
            (
                Transport::Http { headers, .. },
                Transport::Http {
                    headers: current, ..
                },
            ) => {
                let mut current = current.clone();
                if authorizes && !variables::authorizes(headers) {
                    current.retain(|name, _| !name.eq_ignore_ascii_case("authorization"));
                }
                variables::complete(headers, &current, str::eq_ignore_ascii_case)
            }
            _ => false,
        };
        draft.transport = self.transport;
        if draft.label.is_empty() {
            draft.label = self.name;
        }
        kept
    }
}

/// The arguments, or the address, that are still examples to replace.
pub(super) fn examples(transport: &Transport) -> impl Iterator<Item = &str> {
    let words = match transport {
        Transport::Stdio { args, .. } => args.as_slice(),
        Transport::Http { url, .. } => std::slice::from_ref(url),
    };
    words
        .iter()
        .map(String::as_str)
        .filter(|word| is_example(word))
}

/// Whether `transport` has something to complete before it starts: a missing
/// value, or an example that `before` did not have. An example saved as it is
/// was meant.
pub(super) fn needs_review(transport: &Transport, before: &Transport) -> bool {
    variables::any_missing(transport.values())
        || examples(transport).any(|word| !examples(before).any(|known| known == word))
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        clippy::panic,
        reason = "fixture failures must fail the test"
    )]
    use super::*;

    const GUIDE: &str = r#"{
        "command": "uvx",
        "args": ["--python", "3.12", "--from", "git+https://example.org/me/music-mcp@a854b00", "music-mcp"],
        "env": {
            "MUSIC_CLIENT_ID": "<your client id>",
            "MUSIC_REDIRECT_URI": "http://127.0.0.1:8080/callback",
            "MUSIC_SECRET": "${MY_SECRET}"
        }
    }"#;

    fn draft() -> Server {
        Server {
            id: String::new(),
            label: String::new(),
            reconnect_on_start: None,
            legacy: false,
            transport: Transport::empty(false),
            timeout_seconds: 30,
        }
    }

    fn pasted(text: &str) -> Server {
        let mut draft = draft();
        parse(text)
            .unwrap()
            .unwrap_or_else(|error| panic!("{error}"))
            .apply(&mut draft);
        draft
    }

    fn refused(text: &str) -> String {
        parse(text).unwrap().err().unwrap()
    }

    #[test]
    fn a_published_configuration_fills_in_the_server() {
        let server = pasted(GUIDE);
        assert_eq!(server.label, "music-mcp");
        assert!(variables::any_missing(server.transport.values()));
        let Transport::Stdio {
            program,
            args,
            environment,
        } = &server.transport
        else {
            panic!("Expected stdio")
        };
        assert_eq!(program, "uvx");
        assert_eq!(args.len(), 5);
        assert!(environment["MUSIC_CLIENT_ID"] == Source::Missing("<your client id>".into()));
        assert!(environment["MUSIC_SECRET"] == Source::Host("MY_SECRET".into()));
        let redirect = "http://127.0.0.1:8080/callback".into();
        assert!(environment["MUSIC_REDIRECT_URI"] == Source::Saved { value: redirect });
    }

    #[test]
    fn the_wrappers_of_other_clients_give_the_name() {
        let entry = r#"{"command":"npx","args":["-y","@scope/mcp@latest"],"autoApprove":["all"]}"#;
        for text in [
            format!(r#"{{"mcpServers":{{"browser":{entry}}}}}"#),
            format!(r#"{{"servers":{{"browser":{entry}}},"inputs":[]}}"#),
            format!(r#"{{"mcp":{{"servers":{{"browser":{entry}}}}}}}"#),
            format!(r#"{{"browser":{entry}}}"#),
            format!(r#""browser": {entry},"#),
        ] {
            let server = pasted(&text);
            assert_eq!(server.label, "browser", "{text}");
            assert!(!needs_review(&server.transport, &Transport::empty(false)));
        }
        assert_eq!(pasted(entry).label, "", "`mcp` alone names nothing");
    }

    #[test]
    fn a_remote_server_keeps_its_headers_and_its_bearer_variable() {
        let text = r#"{"type":"http","url":"https://mcp.example.com/mcp",
            "headers":{"Authorization":"Bearer ${TOKEN}","X-Region":"eu"}}"#;
        let server = pasted(text);
        assert_eq!(server.label, "mcp.example.com");
        let Transport::Http {
            bearer_env,
            headers,
            ..
        } = &server.transport
        else {
            panic!("Expected HTTP")
        };
        assert_eq!(bearer_env.as_deref(), Some("TOKEN"));
        assert_eq!(headers.len(), 1);
        assert!(server.transport.validate().is_ok());
        let prompted = text.replace("${TOKEN}", "${input:token}");
        assert!(variables::any_missing(pasted(&prompted).transport.values()));
    }

    #[test]
    fn pasting_a_newer_version_keeps_the_values_already_entered() {
        let mut server = pasted(GUIDE);
        let entered = Source::Saved {
            value: "entered".into(),
        };
        server
            .transport
            .values_mut()
            .insert("MUSIC_CLIENT_ID".into(), entered.clone());
        server.label = "Music".into();
        let newer = GUIDE.replace("a854b00", "b965c11");
        parse(&newer)
            .unwrap()
            .unwrap_or_else(|error| panic!("{error}"))
            .apply(&mut server);
        assert!(server.transport.values()["MUSIC_CLIENT_ID"] == entered);
        assert_eq!(server.label, "Music");
        let Transport::Stdio { args, .. } = &server.transport else {
            panic!("Expected stdio")
        };
        assert!(args[3].ends_with("b965c11"));
    }

    #[test]
    fn commands_and_addresses_are_left_alone() {
        for text in [
            "",
            "npx -y tool",
            r#""/A path/tool" --flag"#,
            "https://mcp.example.com",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_refused_paste_says_why_without_repeating_it() {
        for (text, reason) in [
            (
                r#"{"command":"x","env":{"K":"fixture-secret"}"#,
                "invalid at line 1",
            ),
            (
                r#"{"command":"x","env":"fixture-secret"}"#,
                "needs a command",
            ),
            (r#"{"a":{"command":"x"},"b":{"command":"y"}}"#, "2 servers"),
            (r#"{"command":"x","cwd":"/fixture-secret"}"#, "cwd"),
            (r#"{"command":"x","envFile":"fixture-secret"}"#, "envFile"),
            (r#"{"type":"sse","url":"https://example.com/sse"}"#, "SSE"),
            (
                r#"{"command":"x","env":{"K":"a${fixture-secret}"}}"#,
                "whole value of K",
            ),
            ("{}", "needs a command"),
        ] {
            let error = refused(text);
            assert!(error.contains(reason), "{error}");
            assert!(!error.contains("fixture-secret"), "{error}");
        }
    }

    /// Review finding: an example among the arguments asked for a review, with
    /// nothing said of what to replace, and again on each later save.
    #[test]
    fn an_example_among_the_arguments_is_pointed_out_once() {
        let text = r#"{"command":"npx","args":["-y","files-mcp","/path/to/allowed/dir"]}"#;
        let server = pasted(text).transport;
        assert!(examples(&server).eq(["/path/to/allowed/dir"]));
        assert!(needs_review(&server, &Transport::empty(false)));
        assert!(!needs_review(&server, &server));
        let another = text.replace("dir\"", "dir\",\"<project>\"");
        assert!(needs_review(&pasted(&another).transport, &server));
    }
}
