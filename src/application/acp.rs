//! An ACP client launches this process and opens independent Code conversations.

mod display;
mod history;
mod session;
mod turn;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use acp::v1::{ConnectionTo, Responder, schema::*};
use acp::{on_receive_notification, on_receive_request};
use agent_client_protocol as acp;
use tokio::sync::{mpsc, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::config::Cli;

type Peer = ConnectionTo<acp::Client>;
type Sessions = Mutex<HashMap<SessionId, Session>>;

#[derive(Clone)]
struct Session {
    input: mpsc::Sender<Input>,
    closed: watch::Receiver<Option<acp::Result<()>>>,
}

enum Input {
    Prompt(PromptRequest, Box<Responder<PromptResponse>>),
    Cancel,
    Close,
}

fn invalid(message: &str) -> acp::Error {
    acp::Error::new(acp::ErrorCode::INVALID_PARAMS, message)
}

fn failed(message: impl ToString) -> acp::Error {
    acp::Error::new(acp::ErrorCode::INTERNAL_ERROR, message.to_string())
}

pub(crate) async fn run(cli: Cli) -> crate::Result<()> {
    let sessions = Arc::new(Sessions::default());
    let stop = CancellationToken::new();
    let tasks = TaskTracker::new();
    let initialized = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering;
    let open = |request, reply: session::Opening, peer| {
        if !initialized.load(Ordering::Acquire) {
            return reply.reject(acp::Error::invalid_request());
        }
        tasks.spawn(session::serve(
            cli.clone(),
            request,
            reply,
            peer,
            sessions.clone(),
            stop.clone(),
        ));
        Ok(())
    };
    let agent = acp::Agent
        .v1()
        .name("roomkit-code")
        .on_receive_request(
            async |request: InitializeRequest, reply, _| {
                initialized.store(true, Ordering::Release);
                reply.respond(initialization(&request.client_capabilities))
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async |request: NewSessionRequest, reply, peer| {
                open(request, session::Opening::New(reply), peer)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async |request: LoadSessionRequest, reply, peer| {
                let params = NewSessionRequest::new(request.cwd)
                    .additional_directories(request.additional_directories)
                    .mcp_servers(request.mcp_servers);
                open(
                    params,
                    session::Opening::Load(request.session_id, reply),
                    peer,
                )
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async |request: PromptRequest, reply, _| {
                let id = request.session_id.clone();
                let session = crate::sync::lock(&sessions).get(&id).cloned();
                let Some(session) = session else {
                    return reply.respond_with_error(Error::session_not_found(id).into());
                };
                let Ok(slot) = session.input.try_reserve() else {
                    return reply.respond_with_error(failed("Code session is closing or busy"));
                };
                slot.send(Input::Prompt(request, Box::new(reply)));
                Ok(())
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            async |cancel: CancelNotification, _| {
                let session = crate::sync::lock(&sessions)
                    .get(&cancel.session_id)
                    .cloned();
                if let Some(session) = session {
                    let _ = session.input.send(Input::Cancel).await;
                }
                Ok(())
            },
            on_receive_notification!(),
        )
        .on_receive_request(
            async |close: CloseSessionRequest, reply, peer| {
                close_session(&sessions, close.session_id, reply, peer).await
            },
            on_receive_request!(),
        );
    let signals = super::signals::listen()?;
    let result = tokio::select! {
        result = agent.connect_to(acp::Stdio::new()) => result,
        _ = signals.wait() => Ok(()),
    };
    stop.cancel();
    tasks.close();
    tasks.wait().await;
    Ok(result?)
}

async fn close_session(
    sessions: &Sessions,
    id: SessionId,
    reply: Responder<CloseSessionResponse>,
    peer: Peer,
) -> acp::Result<()> {
    let session = crate::sync::lock(sessions).get(&id).cloned();
    let Some(mut session) = session else {
        return reply.respond(CloseSessionResponse::new());
    };
    let _ = session.input.send(Input::Close).await;
    peer.spawn(async move {
        let closed = session
            .closed
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|result| result.clone())
            .unwrap_or_else(|| Err(failed("Session closed unexpectedly")));
        reply.respond_with_result(closed.map(|()| CloseSessionResponse::new()))
    })
}

/// The session cannot start before the person connects a provider: the editor
/// offers the methods `initialization` advertised, and shows `reason`.
fn sign_in_required(reason: &str) -> acp::Error {
    acp::Error::new(
        acp::ErrorCode::AUTH_REQUIRED,
        format!("{reason}. To set up RoomKit Code, run `roomkit-code --setup` in a terminal."),
    )
}

/// The setup screens, which the editor opens in a terminal by adding the
/// option to this launch. The protocol reserves the method for editors that
/// say they can.
fn sign_in_methods(client: &ClientCapabilities) -> Vec<AuthMethod> {
    if !client.auth.terminal {
        return Vec::new();
    }
    vec![AuthMethod::Terminal(
        AuthMethodTerminal::new("setup", "Set up RoomKit Code")
            .description(
                "Connect an account, an API key or a local model, and choose a model".to_owned(),
            )
            .args(vec!["--setup".into()]),
    )]
}

fn initialization(client: &ClientCapabilities) -> InitializeResponse {
    let sessions = SessionCapabilities::new().close(SessionCloseCapabilities::new());
    InitializeResponse::new(acp::schema::ProtocolVersion::V1)
        .agent_info(Implementation::new(
            "roomkit-code",
            env!("CARGO_PKG_VERSION"),
        ))
        .agent_capabilities(
            AgentCapabilities::new()
                .load_session(true)
                .session_capabilities(sessions),
        )
        .auth_methods(sign_in_methods(client))
}
