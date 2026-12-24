//! A protected resource and its advertised authorization server, both on loopback.
#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use axum::{
    Json, Router,
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

#[derive(Clone)]
struct Mock {
    base: String,
    challenge: Arc<Mutex<String>>,
    exchanges: Arc<AtomicUsize>,
    writing: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
}
async fn resource(State(m): State<Mock>, headers: HeaderMap, Json(msg): Json<Value>) -> Response {
    let token = format!("Bearer access-{}", m.exchanges.load(Ordering::SeqCst));
    if headers.get("authorization").and_then(|h| h.to_str().ok()) != Some(&token) {
        return (
            StatusCode::UNAUTHORIZED,
            [(
                "www-authenticate",
                format!(
                    "Bearer resource_metadata=\"{}/protected\", scope=\"tools\"",
                    m.base
                ),
            )],
        )
            .into_response();
    }
    let result = match msg["method"].as_str().unwrap() {
        "server/discover" => return StatusCode::BAD_REQUEST.into_response(),
        "initialize" => {
            json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"test","version":"1"}})
        }
        "notifications/initialized" => return StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            let mut tools = vec![json!({"name":"read","inputSchema":{"type":"object"}})];
            if m.writing.load(Ordering::SeqCst) {
                tools.push(json!({"name":"send_message","inputSchema":{"type":"object"}}));
            }
            json!({"tools":tools})
        }
        "tools/call" => {
            m.calls.fetch_add(1, Ordering::SeqCst);
            json!({"content":[{"type":"text","text":"ok"}]})
        }
        _ => json!({}),
    };
    Json(json!({"jsonrpc":"2.0","id":msg["id"],"result":result})).into_response()
}
async fn token(State(m): State<Mock>, Form(body): Form<BTreeMap<String, String>>) -> Json<Value> {
    assert_eq!(body["resource"], format!("{}/mcp", m.base));
    if body["grant_type"] == "authorization_code" {
        assert_eq!(body["code"], "fixture");
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(body["code_verifier"].as_bytes())),
            *m.challenge.lock().unwrap()
        );
    } else {
        assert_eq!(body["refresh_token"], "refresh");
    }
    let seq = m.exchanges.fetch_add(1, Ordering::SeqCst) + 1;
    Json(
        json!({"access_token":format!("access-{seq}"),"token_type":"Bearer","refresh_token":"refresh","expires_in":3600}),
    )
}
impl Mock {
    async fn start() -> (Self, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let m = Self {
            base: format!("http://{}", listener.local_addr().unwrap()),
            challenge: Default::default(),
            exchanges: Default::default(),
            writing: Default::default(),
            calls: Default::default(),
        };
        let app=Router::new().route("/mcp",post(resource))
        .route("/protected",get(|State(m):State<Mock>|async move{Json(json!({"resource":format!("{}/mcp",m.base),"authorization_servers":[m.base],"scopes_supported":["tools","write"]}))}))
        .route("/.well-known/oauth-authorization-server",get(|State(m):State<Mock>|async move{Json(json!({"issuer":m.base,"authorization_endpoint":format!("{}/authorize",m.base),"token_endpoint":format!("{}/token",m.base),"registration_endpoint":format!("{}/register",m.base),"response_types_supported":["code"],"code_challenge_methods_supported":["S256"]}))}))
        .route("/register",post(|Json(req):Json<Value>|async move{assert_eq!(req["application_type"],"native");(StatusCode::CREATED,Json(json!({"client_id":"desktop","redirect_uris":req["redirect_uris"]}))) }))
        .route("/token",post(token)).with_state(m.clone());
        (
            m,
            tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            }),
        )
    }
    async fn browser(self, url: String, expected_scopes: &str) -> Result<(), String> {
        let url = Url::parse(&url).unwrap();
        let params: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["client_id"], "desktop");
        assert_eq!(params["resource"], format!("{}/mcp", self.base));
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(params["scope"], expected_scopes);
        self.writing.store(
            params["scope"].split_whitespace().any(|s| s == "write"),
            Ordering::SeqCst,
        );
        *self.challenge.lock().unwrap() = params["code_challenge"].clone();
        // Browsers follow the redirect after the launcher has returned.
        tokio::spawn(async move {
            let mut redirect = Url::parse(&params["redirect_uri"]).unwrap();
            redirect
                .query_pairs_mut()
                .append_pair("code", "fixture")
                .append_pair("state", "wrong");
            assert_eq!(reqwest::get(redirect.clone()).await.unwrap().status(), 400);
            redirect.set_query(None);
            redirect
                .query_pairs_mut()
                .append_pair("state", &params["state"])
                .append_pair("code", "fixture");
            assert_eq!(reqwest::get(redirect).await.unwrap().status(), 200);
        });
        Ok(())
    }
}
fn fixture_server(m: &Mock) -> Server {
    Server {
        id: "fixture".into(),
        label: "Dice".into(),
        timeout_seconds: 5,
        reconnect_on_start: None,
        legacy: false,
        transport: Transport::Http {
            url: format!("{}/mcp", m.base),
            auth: HttpAuth::OAuth2 {
                client_id: String::new(),
                secret_env: String::new(),
                scopes: String::new(),
                callback_port: 0,
            },
            bearer_env: None,
            headers: Default::default(),
        },
    }
}

#[tokio::test]
async fn browser_pkce_persistence_and_refresh_before_a_tool_call() {
    let (m, worker) = Mock::start().await;
    let dir = tempfile::tempdir().unwrap();
    let server = fixture_server(&m);
    assert!(
        sign_in(&server, dir.path(), SignIn::SavedOnly, |_| async {
            panic!("Startup opened a browser")
        })
        .await
        .is_err()
    );
    let browser = m.clone();
    let (first, _) = sign_in(&server, dir.path(), SignIn::Interactive, |url| {
        browser.browser(url, "tools")
    })
    .await
    .unwrap();
    assert_eq!(first.get_access_token().await.unwrap(), "access-1");
    drop(first);
    let path = grant_path(dir.path(), "fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let (provider, live) = Connector::new(&server, dir.path())
        .unwrap()
        .authorize(
            dir.path(),
            dir.path(),
            CancellationToken::new(),
            SignIn::SavedOnly,
        )
        .await
        .unwrap();
    provider.connect().await.unwrap();
    let handler = provider.as_tool_handler(Default::default()).unwrap();
    let live = live.unwrap();
    let (granted, other) = live.permissions().await;
    assert_eq!(granted.unwrap(), ["tools"]);
    assert_eq!(other, ["write"]);
    let handler = live.handler(provider.clone(), handler);
    let mut record = Document::<Option<Grant>>::load(path.clone()).unwrap();
    let mut data = record.value.take().unwrap();
    data.credentials.token_received_at = Some(0);
    record.save(Some(data)).unwrap();
    handler
        .call("mcp__fixture__read".into(), Default::default())
        .await
        .unwrap();
    assert_eq!(m.exchanges.load(Ordering::SeqCst), 2);
    assert_eq!(m.calls.load(Ordering::SeqCst), 1);
    provider.close().await;
    forget(dir.path(), &server.id).unwrap();
    assert!(
        Document::<Option<Grant>>::load(path)
            .unwrap()
            .value
            .is_none()
    );
    worker.abort();
}

#[tokio::test]
async fn changing_scopes_reauthorizes_and_lists_the_new_tool() {
    let (m, worker) = Mock::start().await;
    let dir = tempfile::tempdir().unwrap();
    let mut server = fixture_server(&m);
    for (configured, expected, tools) in [
        ("", "tools", vec!["read"]),
        ("tools write", "tools write", vec!["read", "send_message"]),
    ] {
        let Transport::Http {
            auth: HttpAuth::OAuth2 { scopes, .. },
            ..
        } = &mut server.transport
        else {
            unreachable!()
        };
        *scopes = configured.to_owned();
        let browser = m.clone();
        sign_in(&server, dir.path(), SignIn::Interactive, |url| {
            browser.browser(url, expected)
        })
        .await
        .unwrap();
        let (provider, live) = Connector::new(&server, dir.path())
            .unwrap()
            .authorize(
                dir.path(),
                dir.path(),
                CancellationToken::new(),
                SignIn::SavedOnly,
            )
            .await
            .unwrap();
        provider.connect().await.unwrap();
        assert_eq!(
            provider
                .get_tools()
                .unwrap()
                .into_iter()
                .map(|tool| tool.name)
                .collect::<Vec<_>>(),
            tools
        );
        let (granted, _) = live.unwrap().permissions().await;
        assert_eq!(
            granted.unwrap(),
            expected.split_whitespace().collect::<Vec<_>>()
        );
        provider.close().await;
    }
    assert_eq!(m.calls.load(Ordering::SeqCst), 0);
    worker.abort();
}

#[tokio::test]
async fn basic_and_api_key_send_the_configured_header() {
    use base64::engine::general_purpose::STANDARD;
    let value = std::env::var("PATH").unwrap();
    for (auth, header, expected) in [
        (
            HttpAuth::Basic {
                username: "tester".into(),
                password_env: "PATH".into(),
            },
            "authorization",
            format!("Basic {}", STANDARD.encode(format!("tester:{value}"))),
        ),
        (
            HttpAuth::ApiKey {
                header: "X-Test-Key".into(),
                variable: "PATH".into(),
            },
            "x-test-key",
            value.clone(),
        ),
    ] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let seen = Arc::new(AtomicUsize::new(0));
        let hits = seen.clone();
        let app = Router::new().route(
            "/mcp",
            post(move |headers: HeaderMap| {
                let ok =
                    headers.get(header).and_then(|v| v.to_str().ok()) == Some(expected.as_str());
                if ok {
                    hits.fetch_add(1, Ordering::SeqCst);
                }
                async { StatusCode::FORBIDDEN }
            }),
        );
        let worker = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let server = Server {
            id: "fixture".into(),
            label: "Remote".into(),
            reconnect_on_start: None,
            legacy: false,
            transport: Transport::Http {
                url,
                auth,
                bearer_env: None,
                headers: Default::default(),
            },
            timeout_seconds: 2,
        };
        let provider = server.connection(Path::new(".")).unwrap();
        assert!(provider.connect().await.is_err());
        assert!(seen.load(Ordering::SeqCst) > 0);
        worker.abort();
    }
}
