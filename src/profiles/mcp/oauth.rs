//! Native authorization-code flow for Streamable HTTP servers.
use super::config::{HttpAuth, Server, Transport, credential};
use super::variables::{self, Values};
use crate::storage::{FileLease, document::Document};
use oauth2::TokenResponse;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialRefreshGuard, CredentialStore, OAuthClientConfig, StoredCredentials,
};
use roomkit_mcp::{McpHeaders, McpToolProvider};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::{OwnedRwLockReadGuard, RwLock};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use tokio_util::sync::CancellationToken;
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SignIn {
    Interactive,
    SavedOnly,
}

pub(super) enum Connector {
    Ready(McpToolProvider),
    Browser(Box<Server>),
}
impl Connector {
    pub fn new(server: &Server, workspace: &Path) -> Result<Self, String> {
        if let Transport::Http {
            auth: HttpAuth::OAuth2 { secret_env, .. },
            ..
        } = &server.transport
        {
            // Resolve environment references before replacing a working configuration.
            server.connection_with_token(workspace, Some(("validation", McpHeaders::default())))?;
            if !secret_env.is_empty() {
                credential(secret_env)?;
            }
            Ok(Self::Browser(Box::new(server.clone())))
        } else {
            server.connection(workspace).map(Self::Ready)
        }
    }
    pub(super) async fn authorize(
        self,
        directory: &Path,
        workspace: &Path,
        stop: CancellationToken,
        mode: SignIn,
    ) -> Result<(McpToolProvider, Option<Arc<Live>>), String> {
        match self {
            Self::Ready(provider) => Ok((provider, None)),
            Self::Browser(server) => {
                let (manager, store) = sign_in(&server, directory, mode, open_browser).await?;
                let token = manager.get_access_token().await.map_err(user_error)?;
                let headers = McpHeaders::default();
                let provider =
                    server.connection_with_token(workspace, Some((&token, headers.clone())))?;
                let live = Arc::new(Live {
                    manager,
                    store,
                    headers,
                    token: Arc::new(RwLock::new(token)),
                    stop,
                });
                Ok((provider, Some(live)))
            }
        }
    }
}

/// Keeps the authorized transport open until this call finishes.
pub(crate) struct GrantLease {
    _guard: OwnedRwLockReadGuard<String>,
}

/// HTTP headers are fixed at handshake. Rotate the transport between tool calls.
pub(super) struct Live {
    manager: AuthorizationManager,
    store: Store,
    headers: McpHeaders,
    token: Arc<RwLock<String>>,
    stop: CancellationToken,
}
impl Live {
    /// Scopes for the token on this transport and other scope names discovered by OAuth.
    /// Reading the panel never refreshes credentials or requests more permissions.
    pub(super) async fn permissions(&self) -> (Option<Vec<String>>, Vec<String>) {
        let token = self.token.read().await;
        let granted = self
            .store
            .load()
            .await
            .ok()
            .flatten()
            .and_then(|credentials| {
                let response = credentials.token_response?;
                if response.access_token().secret() != &*token {
                    return None;
                }
                response
                    .scopes()
                    .map(|scopes| {
                        scopes
                            .iter()
                            .map(|scope| scope.as_str().to_owned())
                            .collect()
                    })
                    .or_else(|| {
                        (!credentials.granted_scopes.is_empty())
                            .then_some(credentials.granted_scopes)
                    })
            });
        let mut available = self.manager.select_scopes(None, &[]);
        available.retain(|scope| !granted.as_ref().is_some_and(|g| g.contains(scope)));
        (granted, available)
    }

    pub fn cancel(&self) {
        self.stop.cancel();
    }
    pub async fn ready(&self, server: &McpToolProvider) -> Result<GrantLease, String> {
        let current = self.token.clone().read_owned().await;
        if self.stop.is_cancelled() {
            return Err("MCP connection closed".into());
        }
        if self.manager.get_access_token().await.map_err(user_error)? == *current
            && server.connected()
        {
            return Ok(GrantLease { _guard: current });
        }
        drop(current);
        let mut current = self.token.clone().write_owned().await;
        let fresh = self.manager.get_access_token().await.map_err(user_error)?;
        if *current != fresh || !server.connected() {
            self.headers
                .insert("authorization".into(), format!("Bearer {fresh}"));
            server.close().await;
            server
                .connect_until(self.stop.cancelled())
                .await
                .map_err(|e| super::runtime::failure(&e).to_owned())?;
            *current = fresh;
        }
        Ok(GrantLease {
            _guard: current.downgrade(),
        })
    }
    pub fn handler(
        self: &Arc<Self>,
        server: McpToolProvider,
        next: roomkit_ai::ToolHandler,
    ) -> roomkit_ai::ToolHandler {
        let live = self.clone();
        roomkit_ai::ToolHandler::new(move |name, args| {
            let (live, server, next) = (live.clone(), server.clone(), next.clone());
            async move {
                let _guard = live
                    .ready(&server)
                    .await
                    .map_err(roomkit_ai::ToolError::Failed)?;
                next.call(name, args).await
            }
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Grant {
    binding: String,
    credentials: StoredCredentials,
}

#[derive(Clone)]
struct Store {
    path: PathBuf,
    binding: String,
}

fn grant_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("mcp-oauth-{id}.json"))
}

pub(in crate::profiles) fn forget(directory: &Path, id: &str) -> Result<(), String> {
    let path = grant_path(directory, id);
    let mut record = Document::<Option<Grant>>::load(path.clone())?;
    if record.value.is_some() {
        let lock = crate::storage::private_file(&path.with_extension("refresh.lock"))
            .map_err(|_| "Cannot open the OAuth credential lock")?;
        let _guard = FileLease::exclusive(lock)
            .map_err(|_| "OAuth sign-in is being refreshed. Try again shortly.")?;
        record.save(None)?;
    }
    Ok(())
}

impl Store {
    fn document(&self) -> Result<Document<Option<Grant>>, AuthError> {
        Document::load(self.path.clone()).map_err(AuthError::CredentialStoreError)
    }
}
#[async_trait::async_trait]
impl CredentialStore for Store {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        Ok(self
            .document()?
            .value
            .filter(|grant| grant.binding == self.binding)
            .map(|grant| grant.credentials))
    }
    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        self.document()?
            .save(Some(Grant {
                binding: self.binding.clone(),
                credentials,
            }))
            .map_err(AuthError::CredentialStoreError)
    }
    async fn clear(&self) -> Result<(), AuthError> {
        let mut doc = self.document()?;
        if doc
            .value
            .as_ref()
            .is_some_and(|grant| grant.binding == self.binding)
        {
            doc.save(None).map_err(AuthError::CredentialStoreError)?;
        }
        Ok(())
    }
    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let fail = |_: std::io::Error| {
            AuthError::CredentialStoreError("Cannot lock OAuth credentials".into())
        };
        let file = crate::storage::private_file(&self.path.with_extension("refresh.lock"))
            .map_err(fail)?;
        Ok(Some(CredentialRefreshGuard::new(
            FileLease::exclusive_async(file).await.map_err(fail)?,
        )))
    }
}
fn user_error(error: AuthError) -> String {
    let message = match error {
        AuthError::RegistrationFailed(_) => {
            "Automatic OAuth registration could not finish. Check the service or enter a registered client ID and callback port."
        }
        AuthError::PkceUnsupported => {
            "The OAuth service does not advertise PKCE S256, which this desktop sign-in requires."
        }
        AuthError::CredentialStoreError(_) => {
            "Cannot read or save the private OAuth credentials for this project."
        }
        AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_) => {
            "Sign in to this MCP server again."
        }
        AuthError::TokenRefreshFailed(_) => {
            "The OAuth service could not refresh the access token. Check the connection and reconnect."
        }
        AuthError::TokenExchangeFailed(_) => {
            "The OAuth service refused the sign-in. Check the client credentials and registered callback URL."
        }
        _ => {
            "OAuth negotiation failed. Check the MCP endpoint, its authorization metadata and the client settings."
        }
    };
    message.into()
}

async fn challenge(url: &str, headers: &Values) -> Result<Option<String>, String> {
    let client = crate::http_client::builder()
        .map_err(|_| "Cannot initialize TLS")?
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| "Cannot initialize the HTTP client")?;
    // Some servers advertise a nonstandard metadata location only in a 401 challenge.
    let mut request = client.post(url);
    for (header, source) in headers {
        request = request.header(header, source.resolve()?);
    }
    let probe = request
        .header("Accept", "application/json, text/event-stream")
        .json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}))
        .send()
        .await
        .map_err(|_| "Cannot reach the MCP endpoint for OAuth discovery")?;
    let challenge = (probe.status() == reqwest::StatusCode::UNAUTHORIZED).then(|| {
        probe
            .headers()
            .get_all("www-authenticate")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(", ")
    });
    Ok(challenge)
}

async fn sign_in<F, Fut>(
    server: &Server,
    directory: &Path,
    mode: SignIn,
    open: F,
) -> Result<(AuthorizationManager, Store), String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let Transport::Http {
        url,
        auth:
            auth @ HttpAuth::OAuth2 {
                client_id,
                secret_env,
                scopes,
                callback_port,
            },
        headers,
        ..
    } = &server.transport
    else {
        return Err("Select OAuth 2.0 first".into());
    };
    // The SDK builds its own rustls client with DNS filtering for discovered endpoints.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut manager = AuthorizationManager::new(url.as_str())
        .await
        .map_err(user_error)?;
    let challenge = challenge(url, headers).await?;
    let resolution = manager
        .resolve_metadata_from_challenge(challenge.as_deref())
        .await
        .map_err(user_error)?;
    manager.set_metadata(resolution.metadata);
    let binding = serde_json::to_string(&(url, auth, variables::identities(headers)))
        .map_err(|_| "Cannot identify the OAuth connection")?;
    let store = Store {
        path: grant_path(directory, &server.id),
        binding,
    };
    manager.set_credential_store(store.clone());
    let secret = (!secret_env.is_empty())
        .then(|| credential(secret_env))
        .transpose()?;
    let callback = format!("http://127.0.0.1:{callback_port}/callback");
    if manager.initialize_from_store().await.map_err(user_error)? {
        if let Some(secret) = secret.as_ref() {
            manager
                .configure_client(
                    OAuthClientConfig::new(client_id, &callback).with_client_secret(secret),
                )
                .map_err(user_error)?;
        }
        match manager.get_access_token().await {
            Ok(_) => return Ok((manager, store)),
            Err(AuthError::AuthorizationRequired) => {}
            Err(e) => return Err(user_error(e)),
        }
    }
    if mode == SignIn::SavedOnly {
        return Err("Sign-in required · choose Connect in /mcp to authorize this server".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", *callback_port))
        .await
        .map_err(|_| "Cannot open the OAuth callback port on this machine")?;
    let address = listener
        .local_addr()
        .map_err(|_| "Cannot read the OAuth callback port")?;
    let redirect = format!("http://{address}/callback");
    let mut request = AuthorizationRequest::new(&redirect)
        .with_application_type("native")
        .with_client_name("RoomKit Code")
        .with_initial_scope_selection();
    if !client_id.is_empty() {
        request = request.with_preregistered_client(client_id);
    }
    if let Some(secret) = secret {
        request = request.with_client_secret(secret);
    }
    if !scopes.is_empty() {
        request = request.with_scopes(scopes.split_whitespace());
    }
    let session = AuthorizationSession::new(manager, request)
        .await
        .map_err(|(_, err)| user_error(err))?;
    // Some Linux launchers wait for the browser to close. Accept the callback
    // as soon as it arrives, even if the launcher is still running.
    let finish = async {
        let callback = callback_loop(&listener, &session);
        tokio::pin!(callback);
        tokio::select! {
            result=open(session.auth_url.clone())=>{result?;callback.await},
            result=&mut callback=>result,
        }
    };
    tokio::time::timeout(Duration::from_secs(300), finish)
        .await
        .map_err(|_| "Browser sign-in timed out. Reconnect to try again.")??;
    Ok((session.auth_manager, store))
}

async fn open_browser(url: String) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let ok = tokio::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err("Cannot open the default browser on this machine for OAuth sign-in.".into())
    }
}

async fn callback_loop(
    listener: &TcpListener,
    session: &AuthorizationSession,
) -> Result<(), String> {
    let auth = Url::parse(&session.auth_url).map_err(|_| "Invalid OAuth authorization URL")?;
    let state = auth
        .query_pairs()
        .find(|(key, _)| key == "state")
        .ok_or("Missing OAuth sign-in state")?
        .1;
    loop {
        let (mut socket, _) = listener
            .accept()
            .await
            .map_err(|_| "The OAuth callback listener closed")?;
        let mut request = String::new();
        let line = tokio::time::timeout(
            Duration::from_secs(2),
            BufReader::new((&mut socket).take(8192)).read_line(&mut request),
        )
        .await;
        let target = request.split_whitespace().nth(1).unwrap_or_default();
        let url = target
            .strip_prefix("/callback?")
            .filter(|_| {
                request.starts_with("GET ")
                    && request.ends_with("\r\n")
                    && matches!(line, Ok(Ok(_)))
            })
            .and_then(|query| Url::parse(&format!("{}?{query}", session.redirect_uri)).ok());
        let valid = url.filter(|url| {
            url.query_pairs()
                .filter(|(k, _)| k == "state")
                .map(|(_, v)| v)
                .eq(std::iter::once(state.clone()))
        });
        let Some(url) = valid else {
            let _ = socket
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
            continue;
        };
        let result = if url.query_pairs().any(|(k, _)| k == "error") {
            Err("Authorization declined in the browser.".into())
        } else {
            session
                .handle_callback_url(url.as_str())
                .await
                .map(|_| ())
                .map_err(user_error)
        };
        let message = if result.is_ok() {
            "Signed in to RoomKit Code. You can close this tab."
        } else {
            "Sign-in failed. Return to RoomKit Code for details."
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Connection: close\r\nContent-Length: {}\r\n\r\n{message}",
            message.len()
        );
        let _ = socket.write_all(response.as_bytes()).await;
        return result;
    }
}

#[cfg(test)]
mod tests;
