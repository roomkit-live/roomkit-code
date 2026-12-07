//! Private project configuration. Host variables are resolved only at connection time.
use super::variables::{self, Values};
use roomkit_mcp::{
    FromCommandOptions, FromUrlOptions, McpEnvironment, McpHeaders, McpToolProvider,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::profiles) struct Server {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// An explicit connection choice for this project. Older files infer it from tool selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect_on_start: Option<bool>,
    /// A stdio server that last connected by the handshake of the earlier MCP
    /// revisions alone: the next connection starts with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    pub transport: Transport,
    pub timeout_seconds: u64,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::profiles) enum Transport {
    Stdio {
        program: String,
        args: Vec<String>,
        environment: Values,
    },
    Http {
        url: String,
        bearer_env: Option<String>,
        #[serde(default, skip_serializing_if = "HttpAuth::is_none")]
        auth: HttpAuth,
        headers: Values,
    },
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::profiles) enum HttpAuth {
    #[default]
    None,
    ApiKey {
        header: String,
        variable: String,
    },
    Basic {
        username: String,
        password_env: String,
    },
    OAuth2 {
        client_id: String,
        #[serde(default)]
        secret_env: String,
        scopes: String,
        callback_port: u16,
    },
}
impl HttpAuth {
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
    pub(super) fn mode(&self, bearer: &Option<String>) -> &'static str {
        match self {
            Self::ApiKey { .. } => "api_key",
            Self::Basic { .. } => "basic",
            Self::OAuth2 { .. } => "oauth2",
            Self::None if bearer.is_some() => "bearer",
            Self::None => "none",
        }
    }
    fn validate(&self) -> Result<(), String> {
        match self {
            Self::ApiKey {
                header,
                variable: name,
            } if header.trim().is_empty() || !variable(name) => Err(
                "Enter an HTTP header name and the environment variable containing the API key"
                    .into(),
            ),
            Self::Basic {
                username,
                password_env,
            } if username.trim().is_empty()
                || username.len() > 256
                || username.contains(':')
                || username.chars().any(char::is_control)
                || !variable(password_env) =>
            {
                Err(
                    "Enter a Basic username and the environment variable containing its password"
                        .into(),
                )
            }
            Self::OAuth2 {
                client_id,
                secret_env,
                scopes,
                ..
            } if (!secret_env.is_empty() && (client_id.is_empty() || !variable(secret_env)))
                || client_id.len() > 2048
                || scopes.len() > 2048
                || client_id.chars().any(char::is_control)
                || !scopes
                    .bytes()
                    .all(|b| b == b' ' || (b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))) =>
            {
                Err("Enter a valid OAuth client ID and space-separated scopes".into())
            }
            _ => Ok(()),
        }
    }
}
impl Transport {
    pub fn is_http(&self) -> bool {
        matches!(self, Self::Http { .. })
    }
    /// The environment variables of a process, the headers of an endpoint.
    pub(super) fn values(&self) -> &Values {
        match self {
            Self::Stdio { environment, .. } => environment,
            Self::Http { headers, .. } => headers,
        }
    }
    pub(super) fn values_mut(&mut self) -> &mut Values {
        match self {
            Self::Stdio { environment, .. } => environment,
            Self::Http { headers, .. } => headers,
        }
    }
    pub fn empty(http: bool) -> Self {
        if http {
            Self::Http {
                url: String::new(),
                bearer_env: None,
                auth: HttpAuth::None,
                headers: BTreeMap::new(),
            }
        } else {
            Self::Stdio {
                program: String::new(),
                args: vec![],
                environment: BTreeMap::new(),
            }
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Stdio {
                program,
                args,
                environment,
            } => {
                if program.trim().is_empty()
                    || program.len() > 4096
                    || program.chars().any(char::is_control)
                    || !fits_editor(args)
                    || args.len() > 64
                    || args.iter().any(|a| a.len() > 4096 || a.contains('\0'))
                {
                    return Err("Supply a program and at most 64 valid arguments; the JSON array must fit 8192 bytes".into());
                }
                variables::validate(environment)?;
                if !fits_editor(environment)
                    || environment.len() > 32
                    || !environment.keys().all(|name| variable(name))
                {
                    return Err("Use at most 32 environment variables, named with letters, digits and underscores, within 8192 bytes in total".into());
                }
            }
            Self::Http {
                url,
                bearer_env,
                auth,
                headers,
            } => {
                if url.len() > 4096 || url.chars().any(char::is_control) {
                    return Err("Invalid MCP endpoint URL".into());
                }
                if endpoint(url, BTreeMap::new()).is_none() {
                    return Err(
                        "Use an HTTP(S) MCP endpoint without URL credentials or a fragment".into(),
                    );
                }
                auth.validate()?;
                if !auth.is_none() && bearer_env.is_some() {
                    return Err("Choose one HTTP authentication method".into());
                }
                if bearer_env.as_ref().is_some_and(|v| !variable(v)) {
                    return Err(
                        "Bearer token must reference a host environment variable name".into(),
                    );
                }
                variables::validate(headers)?;
                if headers.len() > 32 || !fits_editor(headers) {
                    return Err("Use at most 32 HTTP headers, within 8192 bytes in total".into());
                }
                let credential_header = match auth {
                    HttpAuth::ApiKey { header, .. } => Some(header.as_str()),
                    HttpAuth::None if bearer_env.is_none() => None,
                    _ => Some("authorization"),
                };
                let mut names = std::collections::BTreeSet::new();
                let mut sent = BTreeMap::new();
                for name in headers.keys().map(String::as_str).chain(credential_header) {
                    if !names.insert(name.to_ascii_lowercase()) {
                        return Err("Duplicate HTTP header; configure each header only once".into());
                    }
                    sent.insert(name.to_owned(), "validation".to_owned());
                }
                if endpoint(url, sent).is_none() {
                    return Err("Invalid, duplicate or transport-owned HTTP header".into());
                }
            }
        }
        Ok(())
    }
}
/// The endpoint `url`, sending `headers`, as the MCP client accepts it;
/// none for a URL or a header it refuses.
fn endpoint(url: &str, headers: BTreeMap<String, String>) -> Option<McpToolProvider> {
    let options = FromUrlOptions {
        headers: Some(McpHeaders::new(headers)),
        ..FromUrlOptions::default()
    };
    McpToolProvider::from_url(url, options).ok()
}
fn fits_editor(value: &impl Serialize) -> bool {
    serde_json::to_string(value).is_ok_and(|s| s.len() <= 8192)
}
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
pub(super) fn variable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub(super) fn credential(source: &str) -> Result<String, String> {
    let value = std::env::var(source)
        .map_err(|_| "A required MCP environment variable is missing or not Unicode")?;
    if value.contains('\0') {
        return Err("An MCP environment variable contains an invalid value".into());
    }
    Ok(value)
}
impl Server {
    pub fn name(&self) -> &str {
        if self.label.is_empty() {
            &self.id
        } else {
            &self.label
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.label.chars().count() > 80 || self.label.chars().any(char::is_control) {
            return Err("Use a server name of at most 80 printable characters".into());
        }
        if !valid_id(&self.id) {
            return Err("MCP IDs must contain 1–24 letters, digits or hyphens".into());
        }
        if !(1..=120).contains(&self.timeout_seconds) {
            return Err("Connection timeout must be between 1 and 120 seconds".into());
        }
        self.transport.validate()
    }
    /// Check credential transport before saving a new or edited server.
    pub(in crate::profiles) fn check_credential_transport(&self) -> Result<(), String> {
        if let Transport::Http {
            url,
            bearer_env,
            auth,
            headers,
        } = &self.transport
            && (bearer_env.is_some() || !auth.is_none() || !headers.is_empty())
            && crate::http_client::plaintext_to_remote(url)
        {
            return Err(crate::http_client::PLAINTEXT_CREDENTIAL.into());
        }
        Ok(())
    }

    /// The server as configured, its tools served under `mcp__<id>__<tool>`,
    /// not connected yet; the host variables it references are read now.
    pub(super) fn connection(
        &self,
        workspace: &std::path::Path,
    ) -> Result<McpToolProvider, String> {
        self.connection_with_token(workspace, None)
    }
    pub(super) fn connection_with_token(
        &self,
        workspace: &std::path::Path,
        access_token: Option<(&str, McpHeaders)>,
    ) -> Result<McpToolProvider, String> {
        self.validate()?;
        self.check_credential_transport()?;
        let connect_timeout = Duration::from_secs(self.timeout_seconds);
        let label = Some(self.id.clone());
        match &self.transport {
            Transport::Stdio {
                program,
                args,
                environment,
            } => {
                let mut env = BTreeMap::new();
                for (key, source) in environment {
                    env.insert(key.into(), source.resolve()?.into());
                }
                let options = FromCommandOptions {
                    args: args.iter().map(Into::into).collect(),
                    env: Some(McpEnvironment::new(env)),
                    cwd: Some(workspace.to_path_buf()),
                    label,
                    connect_timeout,
                    protocol: if self.legacy { "legacy" } else { "auto" }.into(),
                    ..FromCommandOptions::default()
                };
                McpToolProvider::from_command(program, options)
                    .map_err(|_| "Invalid MCP configuration".into())
            }
            Transport::Http {
                url,
                bearer_env,
                auth,
                headers,
            } => {
                if endpoint(url, BTreeMap::new()).is_none() {
                    return Err("Invalid MCP endpoint".into());
                }
                let mut sent = BTreeMap::new();
                for (name, source) in headers {
                    sent.insert(name.clone(), source.resolve()?);
                    if endpoint(url, sent.clone()).is_none() {
                        return Err(format!("The value of the HTTP header {name} is invalid"));
                    }
                }
                if let Some(source) = bearer_env {
                    let token = credential(source)?;
                    if token.is_empty() {
                        return Err("The MCP bearer environment variable is empty".into());
                    }
                    sent.insert("authorization".into(), format!("Bearer {token}"));
                }
                match auth {
                    HttpAuth::ApiKey { header, variable } => {
                        let key = credential(variable)?;
                        if key.is_empty() {
                            return Err("The API key environment variable is empty".into());
                        }
                        sent.insert(header.clone(), key);
                    }
                    HttpAuth::Basic {
                        username,
                        password_env,
                    } => {
                        use base64::{Engine as _, engine::general_purpose::STANDARD};
                        let password = credential(password_env)?;
                        if password.is_empty() {
                            return Err("The Basic password environment variable is empty".into());
                        }
                        sent.insert(
                            "authorization".into(),
                            format!(
                                "Basic {}",
                                STANDARD.encode(format!("{username}:{password}"))
                            ),
                        );
                    }
                    HttpAuth::OAuth2 { .. } => {
                        let (token, _) = access_token
                            .as_ref()
                            .ok_or("Sign in to this MCP server with OAuth 2.0")?;
                        sent.insert("authorization".into(), format!("Bearer {token}"));
                    }
                    HttpAuth::None => {}
                }
                let headers = access_token.map(|(_, headers)| headers).unwrap_or_default();
                headers.replace(sent);
                let options = FromUrlOptions {
                    headers: Some(headers),
                    label,
                    connect_timeout,
                    ..FromUrlOptions::default()
                };
                McpToolProvider::from_url(url, options)
                    .map_err(|_| "The MCP Authorization header contains an invalid value".into())
            }
        }
    }
}
/// `mcp.json`, schema 2: another schema is refused when the file is read,
/// before it replaces the loaded configuration.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::profiles) struct Servers {
    #[serde(deserialize_with = "current_schema")]
    pub schema: u32,
    pub servers: BTreeMap<String, Server>,
}
impl Default for Servers {
    fn default() -> Self {
        Self {
            schema: 2,
            servers: BTreeMap::new(),
        }
    }
}
fn current_schema<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let schema = u32::deserialize(deserializer)?;
    if schema != 2 {
        return Err(serde::de::Error::custom(
            "Unsupported MCP configuration version",
        ));
    }
    Ok(schema)
}

impl Servers {
    /// A stable tool namespace derived once from the display name. Existing
    /// selections, saved conversations and CLI references keep it after a rename.
    pub fn unused_id(&self, label: &str) -> String {
        let slug = label
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase();
        let base = if slug.is_empty() { "server" } else { &slug };
        let prefix = |n: usize| base[..base.len().min(n)].trim_end_matches('-');
        let mut id = prefix(24).to_owned();
        let mut n = 2;
        while self.servers.contains_key(&id) {
            let suffix = format!("-{n}");
            id = format!("{}{suffix}", prefix(24 - suffix.len()));
            n += 1;
        }
        id
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 2 || self.servers.len() > 32 {
            return Err("Unsupported MCP configuration version or more than 32 servers".into());
        }
        for (id, server) in &self.servers {
            server.validate()?;
            if id != &server.id {
                return Err("MCP server identity does not match its key".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::unwrap_used, reason = "fixture failures must fail the test")]
    use super::super::variables::Source;
    use super::*;

    fn server() -> Server {
        Server {
            id: "fixture".into(),
            label: String::new(),
            reconnect_on_start: None,
            legacy: false,
            transport: Transport::Stdio {
                program: "fixture-server".into(),
                args: vec![],
                environment: BTreeMap::new(),
            },
            timeout_seconds: 30,
        }
    }

    #[test]
    fn existing_aliases_survive_renaming_and_new_names_cannot_collide() {
        let mut saved = Servers::default();
        let mut legacy = server();
        assert_eq!(legacy.name(), "fixture");
        legacy.label = "My dice".into();
        assert_eq!(legacy.id, "fixture");
        assert_eq!(legacy.name(), "My dice");
        saved.servers.insert(legacy.id.clone(), legacy);
        assert_eq!(saved.unused_id("Fixture"), "fixture-2");
        assert_eq!(saved.unused_id("Dice & Dragons"), "dice-dragons");
        assert_eq!(saved.unused_id("🎲"), "server");
        assert!(valid_id(&saved.unused_id(&"a".repeat(80))));
    }

    #[test]
    fn saved_arguments_must_fit_the_editor_after_json_escaping() {
        let mut value = server();
        let Transport::Stdio { args, .. } = &mut value.transport else {
            unreachable!()
        };
        *args = vec!["\n".repeat(4096)];
        assert!(
            value.validate().is_err(),
            "JSON escapes also consume form space"
        );
        let Transport::Stdio { args, .. } = &mut value.transport else {
            unreachable!()
        };
        *args = vec!["x".repeat(4000), "y".repeat(4000)];
        assert!(value.validate().is_ok());
    }

    #[test]
    fn environment_tells_host_references_from_saved_values() {
        let mut value = server();
        let Transport::Stdio { environment, .. } = &mut value.transport else {
            unreachable!()
        };
        environment.insert("API_KEY".into(), Source::Host("MY_SERVICE_KEY".into()));
        assert!(value.validate().is_ok());
        for (source, valid) in [
            (Source::Host("fixture-secret-value".into()), false),
            (Source::Missing("<key>".into()), false),
            (
                Source::Saved {
                    value: "fixture-secret-value".into(),
                },
                true,
            ),
        ] {
            let Transport::Stdio { environment, .. } = &mut value.transport else {
                unreachable!()
            };
            environment.insert("API_KEY".into(), source);
            assert_eq!(value.validate().is_ok(), valid);
        }
    }

    #[test]
    fn ids_cannot_ambiguously_qualify_another_server() {
        let mut value = server();
        for id in [
            "",
            "bad__alias",
            "bad_",
            "bad.name",
            "too-long-server-identifier",
        ] {
            value.id = id.into();
            assert!(value.validate().is_err());
        }
    }
    #[test]
    fn a_configuration_of_another_schema_is_refused_when_read() {
        for schema in [1, 3] {
            let file = serde_json::json!({"schema": schema, "servers": {}});
            assert!(serde_json::from_value::<Servers>(file).is_err());
        }
        let current = serde_json::json!({"schema": 2, "servers": {}});
        assert!(serde_json::from_value::<Servers>(current).is_ok());
    }
    #[test]
    fn rejects_ambiguous_headers_and_literal_credentials() {
        let mut transport = Transport::Http {
            url: "http://localhost/mcp".into(),
            bearer_env: Some("MY_MCP_TOKEN".into()),
            auth: HttpAuth::None,
            headers: BTreeMap::new(),
        };
        assert!(transport.validate().is_ok());
        if let Transport::Http { headers, .. } = &mut transport {
            headers.insert("Authorization".into(), Source::Host("MY_TOKEN".into()));
        }
        assert!(transport.validate().is_err());
        if let Transport::Http {
            headers,
            bearer_env,
            ..
        } = &mut transport
        {
            headers.clear();
            *bearer_env = Some("Bearer secret".into());
        }
        assert!(transport.validate().is_err());
        if let Transport::Http {
            headers,
            bearer_env,
            ..
        } = &mut transport
        {
            *bearer_env = None;
            headers.insert("Mcp-Session-Id".into(), Source::Host("MY_SESSION".into()));
        }
        assert!(transport.validate().is_err());
    }
    #[test]
    fn missing_http_credential_is_reported_without_its_name_or_value() {
        let server = Server {
            id: "fixture".into(),
            label: String::new(),
            timeout_seconds: 30,
            reconnect_on_start: None,
            legacy: false,
            transport: Transport::Http {
                url: "http://localhost/mcp".into(),
                bearer_env: Some("ROOMKIT_MCP_MISSING_CREDENTIAL_FIXTURE".into()),
                auth: HttpAuth::None,
                headers: BTreeMap::new(),
            },
        };
        let error = server.connection(std::path::Path::new(".")).err().unwrap();
        assert!(error.contains("missing"));
        assert!(!error.contains("ROOMKIT_MCP_MISSING"));
    }
}
