//! Interoperability with the RoomKit ACP client, launching the real binary over pipes.
#![allow(
    clippy::unwrap_used,
    reason = "Fixtures fail immediately on unexpected responses"
)]

use agent_client_protocol::{schema::ProtocolVersion, v1::schema::*};
use axum::{Json, Router, extract::State, routing::post};
use roomkit_acp::{
    AcpClient, AcpConnection, AcpError, AcpTransport, ClientSideConnection, StdioAcpTransport,
};
use serde_json::{Value, json};
use std::{future::Future, path::Path, pin::Pin, sync::Arc, time::Duration};
use tokio::sync::{Mutex, mpsc, oneshot};

type Review = (
    RequestPermissionRequest,
    oneshot::Sender<RequestPermissionOutcome>,
);

struct Editor {
    updates: Mutex<Vec<SessionNotification>>,
    reviews: mpsc::UnboundedSender<Review>,
}

impl AcpClient for Editor {
    fn session_update(
        &self,
        update: SessionNotification,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            self.updates.lock().await.push(update);
        })
    }
    fn request_permission(
        &self,
        request: RequestPermissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<RequestPermissionResponse, AcpError>> + Send + '_>>
    {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            self.reviews.send((request, tx)).unwrap();
            Ok(RequestPermissionResponse::new(
                rx.await.unwrap_or(RequestPermissionOutcome::Cancelled),
            ))
        })
    }
}

type Requests = Arc<Mutex<Vec<Value>>>;

async fn answer(
    State(requests): State<Requests>,
    Json(request): Json<Value>,
) -> ([(&'static str, &'static str); 1], String) {
    let mut calls = requests.lock().await;
    let index = calls.len();
    calls.push(request);
    let tool = match index {
        0 => Some((
            "write",
            json!({"path":"allowed.txt","content":"hello","_roomkit_intent":"write the note"}),
        )),
        2 => Some((
            "write",
            json!({"path":"cancelled.txt","content":"no","_roomkit_intent":"write the second note"}),
        )),
        3 => Some((
            "mcp__acp_fixture__read",
            json!({"_roomkit_intent":"read the fixture"}),
        )),
        6 => Some((
            "write",
            json!({"path":"denied.txt","content":"never","_roomkit_intent":"write a note"}),
        )),
        8 | 10.. => Some((
            "list",
            json!({"path":".","_roomkit_intent":"inspect the workspace"}),
        )),
        _ => None,
    };
    let (delta, reason) = match tool {
        Some((name, arguments)) => (
            json!({"tool_calls":[{"index":0,"id":"same-call-id","type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
            "tool_calls",
        ),
        None if index == 9 => (json!({"content":""}), "length"),
        None => (json!({"content":"Fixture answer."}), "stop"),
    };
    let output = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":delta}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]})
    );
    ([("content-type", "text/event-stream")], output)
}

fn prompt(id: &SessionId, text: &str) -> PromptRequest {
    PromptRequest::new(id.clone(), vec![text.into()])
}

fn approve(reply: oneshot::Sender<RequestPermissionOutcome>) {
    reply
        .send(RequestPermissionOutcome::Selected(
            SelectedPermissionOutcome::new("allow"),
        ))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_isolated_editor_sessions_over_stdio() {
    tokio::time::timeout(Duration::from_secs(45), exercise())
        .await
        .unwrap();
}

type Wire = Arc<ClientSideConnection>;
type Reviews = mpsc::UnboundedReceiver<Review>;

async fn provider() -> (String, Requests, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Requests::default();
    let router = Router::new()
        .route("/v1/chat/completions", post(answer))
        .with_state(requests.clone());
    let server = tokio::spawn(async {
        axum::serve(listener, router).await.unwrap();
    });
    (url, requests, server)
}

async fn connect(root: &Path, url: String) -> (StdioAcpTransport, Wire, Arc<Editor>, Reviews) {
    let state = root.join("state");
    let command = vec![
        env!("CARGO_BIN_EXE_roomkit-code").into(),
        "--acp".into(),
        "--local".into(),
        "--no-auto-title".into(),
        "--max-tool-rounds".into(),
        "2".into(),
        "--base-url".into(),
        url,
        "--model".into(),
        "fixture".into(),
        "--state-dir".into(),
        state.display().to_string(),
    ];
    let transport = StdioAcpTransport::new(command, root, Default::default()).unwrap();
    let (tx, reviews) = mpsc::unbounded_channel();
    let editor = Arc::new(Editor {
        updates: Mutex::default(),
        reviews: tx,
    });
    let wire = Arc::new(transport.open(editor.clone()).await.unwrap());
    let hello = wire
        .initialize(InitializeRequest::new(ProtocolVersion::V1))
        .await
        .unwrap();
    assert_eq!(hello.protocol_version, ProtocolVersion::V1);
    assert!(hello.agent_capabilities.load_session);
    assert!(!state.exists());
    (transport, wire, editor, reviews)
}

/// The absolute path of `python3`: an editor gives its MCP commands so.
fn python() -> String {
    let name = format!("python3{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join(&name))
        .find(|path| path.is_file())
        .unwrap()
        .display()
        .to_string()
}

/// An agent nobody has set up offers its sign-in only to an editor that can
/// open a terminal, and asks every editor for it before a session.
#[tokio::test(flavor = "multi_thread")]
async fn asks_the_editor_to_sign_in_before_the_first_session() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    for terminal in [true, false] {
        let command = vec![
            env!("CARGO_BIN_EXE_roomkit-code").into(),
            "--acp".into(),
            "--state-dir".into(),
            state.display().to_string(),
        ];
        let transport = StdioAcpTransport::new(command, root.path(), Default::default()).unwrap();
        let editor = Arc::new(Editor {
            updates: Mutex::default(),
            reviews: mpsc::unbounded_channel().0,
        });
        let wire = transport.open(editor).await.unwrap();
        let client = ClientCapabilities::new().auth(AuthCapabilities::new().terminal(terminal));
        let hello = wire
            .initialize(InitializeRequest::new(ProtocolVersion::V1).client_capabilities(client))
            .await
            .unwrap();
        assert_eq!(hello.auth_methods.len(), usize::from(terminal));
        assert!(hello.auth_methods.iter().all(
            |method| matches!(method, AuthMethod::Terminal(method) if method.args == ["--setup"])
        ));
        let refused = wire
            .new_session(NewSessionRequest::new(root.path()))
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, AcpError::Rpc { code: -32000, message, .. }
                if message.contains("roomkit-code --setup")),
            "{refused:?}"
        );
        transport.close().await;
    }
}

async fn new_rooms(wire: &Wire, root: &Path, project: &Path) -> (SessionId, SessionId) {
    let invalid = NewSessionRequest::new(root.join("missing"));
    assert!(wire.new_session(invalid).await.is_err());
    let trace = root.join("mcp.trace");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/application/tests/mcp_server.py");
    let mcp = McpServerStdio::new("fixture", python()).args(vec![
        script.display().to_string(),
        "ok".into(),
        root.join("mcp.pid").display().to_string(),
        trace.display().to_string(),
    ]);
    let a = wire
        .new_session(NewSessionRequest::new(project).mcp_servers(vec![McpServer::Stdio(mcp)]))
        .await
        .unwrap()
        .session_id;
    let b = wire
        .new_session(NewSessionRequest::new(project))
        .await
        .unwrap()
        .session_id;
    assert_ne!(a, b);
    assert!(wire.prompt(prompt(&a, " ")).await.is_err());
    (a, b)
}

fn send(wire: &Wire, request: PromptRequest) -> tokio::task::JoinHandle<StopReason> {
    let wire = wire.clone();
    tokio::spawn(async move { wire.prompt(request).await.unwrap().stop_reason })
}

async fn approved_write(
    wire: &Wire,
    reviews: &mut Reviews,
    a: &SessionId,
    project: &Path,
) -> ToolCallId {
    let allowed = send(wire, prompt(a, "First editor request."));
    let (review, reply) = reviews.recv().await.unwrap();
    assert_eq!(&review.session_id, a);
    assert!(format!("{:?}", review.tool_call.fields.content).contains("allowed.txt"));
    let call_id = review.tool_call.tool_call_id;
    approve(reply);
    assert_eq!(allowed.await.unwrap(), StopReason::EndTurn);
    assert_eq!(
        std::fs::read_to_string(project.join("allowed.txt")).unwrap(),
        "hello"
    );
    call_id
}

async fn concurrent_turns(
    wire: &Wire,
    reviews: &mut Reviews,
    a: &SessionId,
    b: &SessionId,
    root: &Path,
) {
    let held = send(wire, prompt(b, "Second editor request."));
    let (review, late_reply) = reviews.recv().await.unwrap();
    assert_eq!(&review.session_id, b);
    assert!(wire.prompt(prompt(b, "Overlap")).await.is_err());
    let linked = PromptRequest::new(
        a.clone(),
        vec![
            "Read this fixture.".into(),
            ContentBlock::ResourceLink(ResourceLink::new("note", "file:///example/note")),
        ],
    );
    let next = send(wire, linked);
    let (review, reply) = reviews.recv().await.unwrap();
    assert_eq!(&review.session_id, a);
    approve(reply);
    assert_eq!(next.await.unwrap(), StopReason::EndTurn);
    assert_eq!(
        std::fs::read_to_string(root.join("mcp.trace"))
            .unwrap()
            .trim(),
        "read"
    );
    wire.cancel(CancelNotification::new(b.clone()))
        .await
        .unwrap();
    assert_eq!(held.await.unwrap(), StopReason::Cancelled);
    let _ = late_reply.send(RequestPermissionOutcome::Selected(
        SelectedPermissionOutcome::new("allow"),
    ));
    assert!(!root.join("project/cancelled.txt").exists());
}

async fn check_updates(editor: &Editor, a: &SessionId, call_id: ToolCallId) {
    let updates = editor.updates.lock().await;
    assert!(updates.iter().any(|u| &u.session_id == a
        && matches!(&u.update, SessionUpdate::ToolCall(call) if call.tool_call_id == call_id)));
    assert!(updates.iter().any(|u| &u.session_id == a && matches!(&u.update, SessionUpdate::ToolCallUpdate(call) if call.tool_call_id == call_id && call.fields.status == Some(ToolCallStatus::Completed))));
    let text: String = updates
        .iter()
        .filter(|u| &u.session_id == a)
        .filter_map(|u| match &u.update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(text, "Fixture answer.".repeat(3));
}

async fn check_history(requests: &Requests) {
    let calls = requests.lock().await;
    assert!(
        calls[0]["tools"]
            .to_string()
            .contains("mcp__acp_fixture__read")
    );
    assert!(!calls[2]["tools"].to_string().contains("mcp__acp_fixture"));
    assert!(
        !calls[2]["messages"]
            .to_string()
            .contains("First editor request.")
    );
    assert!(
        calls[3]["messages"]
            .to_string()
            .contains("file:///example/note")
    );
    assert!(
        calls[3]["messages"]
            .to_string()
            .contains("First editor request.")
    );
}

async fn exercise() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let (url, requests, server) = provider().await;
    let (transport, wire, editor, mut reviews) = connect(root.path(), url).await;
    let (a, b) = new_rooms(&wire, root.path(), &project).await;
    let call_id = approved_write(&wire, &mut reviews, &a, &project).await;
    concurrent_turns(&wire, &mut reviews, &a, &b, root.path()).await;
    assert_eq!(
        send(&wire, prompt(&a, "Continue.")).await.unwrap(),
        StopReason::EndTurn
    );
    check_updates(&editor, &a, call_id).await;
    check_history(&requests).await;
    denied_write(&wire, &mut reviews, &b, &project).await;
    check_limits(&wire, &a).await;
    close_rooms(&wire, a, b).await;
    transport.close().await;
    server.abort();
}

async fn denied_write(wire: &Wire, reviews: &mut Reviews, id: &SessionId, project: &Path) {
    let next = send(wire, prompt(id, "Try another note."));
    let (review, reply) = reviews.recv().await.unwrap();
    assert_eq!(&review.session_id, id);
    reply
        .send(RequestPermissionOutcome::Selected(
            SelectedPermissionOutcome::new("deny"),
        ))
        .unwrap();
    assert_eq!(next.await.unwrap(), StopReason::EndTurn);
    assert!(!project.join("denied.txt").exists());
    assert!(!project.join("cancelled.txt").exists());
}

async fn check_limits(wire: &Wire, a: &SessionId) {
    let truncation = send(wire, prompt(a, "Truncate.")).await.unwrap();
    assert_eq!(truncation, StopReason::MaxTokens);
    assert_eq!(
        send(wire, prompt(a, "Exhaust the tool rounds."))
            .await
            .unwrap(),
        StopReason::MaxTurnRequests
    );
}

async fn close_rooms(wire: &Wire, a: SessionId, b: SessionId) {
    wire.close_session(CloseSessionRequest::new(a.clone()))
        .await
        .unwrap();
    assert!(wire.prompt(prompt(&a, "Closed.")).await.is_err());
    wire.close_session(CloseSessionRequest::new(b))
        .await
        .unwrap();
}
