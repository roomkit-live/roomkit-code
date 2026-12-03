//! An ACP client launches this process and opens independent Code conversations.

mod display;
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
    let agent = acp::Agent
        .v1()
        .name("roomkit-code")
        .on_receive_request(
            async |_: InitializeRequest, reply, _| {
                initialized.store(true, Ordering::Release);
                let capabilities = AgentCapabilities::new().session_capabilities(
                    SessionCapabilities::new().close(SessionCloseCapabilities::new()),
                );
                reply.respond(
                    InitializeResponse::new(acp::schema::ProtocolVersion::V1)
                        .agent_info(Implementation::new(
                            "roomkit-code",
                            env!("CARGO_PKG_VERSION"),
                        ))
                        .agent_capabilities(capabilities),
                )
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async |request: NewSessionRequest, reply, peer| {
                if !initialized.load(Ordering::Acquire) {
                    return reply.respond_with_error(acp::Error::invalid_request());
                }
                let sessions = sessions.clone();
                let cli = cli.clone();
                let stop = stop.clone();
                tasks.spawn(async move {
                    session::serve(cli, request, reply, peer, sessions, stop).await;
                });
                Ok(())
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
                let session = crate::sync::lock(&sessions).get(&close.session_id).cloned();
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
