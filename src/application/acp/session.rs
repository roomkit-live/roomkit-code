//! One application, host connection and tool lifetime per ACP session.

use super::*;
use crate::{application::Application, config::Settings};
use roomkit_tui::connection;

pub(super) enum Opening {
    New(Responder<NewSessionResponse>),
    Load(SessionId, Responder<LoadSessionResponse>),
}

impl Opening {
    pub fn reject(self, error: acp::Error) -> acp::Result<()> {
        match self {
            Self::New(reply) => reply.respond_with_error(error),
            Self::Load(_, reply) => reply.respond_with_error(error),
        }
    }

    fn ready(self, id: SessionId) -> acp::Result<()> {
        match self {
            Self::New(reply) => reply.respond(NewSessionResponse::new(id)),
            Self::Load(_, reply) => reply.respond(LoadSessionResponse::new()),
        }
    }
}

pub(super) async fn serve(
    mut cli: Cli,
    request: NewSessionRequest,
    reply: Opening,
    peer: Peer,
    sessions: Arc<Sessions>,
    stop: CancellationToken,
) {
    let settings = match settings(&mut cli, &request, &reply) {
        Ok(settings) => settings,
        Err(error) => {
            let _ = reply.reject(error);
            return;
        }
    };
    let app = match open(&settings, request.mcp_servers, &stop).await {
        Ok(opened) => opened,
        Err(error) => {
            let _ = reply.reject(error);
            return;
        }
    };
    let id = SessionId::new(app.view.room.to_string());
    let (input, rx) = mpsc::channel(32);
    let (done, closed) = watch::channel(None);
    // IDs address commands across the connection, including when workspaces
    // contain identically named terminal sessions.
    let registered = match crate::sync::lock(&sessions).entry(id.clone()) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(Session { input, closed });
            true
        }
        std::collections::hash_map::Entry::Occupied(_) => false,
    };
    if !registered {
        let _ = app.close().await;
        let _ = reply.reject(invalid("Session already open"));
        return;
    }
    let replay = if matches!(reply, Opening::Load(..)) {
        super::history::replay(&app, &stop, |update| {
            peer.send_notification(SessionNotification::new(id.clone(), update))
        })
        .await
    } else {
        Ok(())
    };
    let rejected = match replay {
        Ok(()) => {
            if reply.ready(id.clone()).is_ok() {
                let (client, host) = connection(super::super::QUEUE);
                let adapter = tokio::spawn(
                    app.session()
                        .run_with_commands(host, app.router(&settings.workspace)),
                );
                turn::Driver::new(&app, client, peer, id.clone())
                    .serve(rx, &stop, &app)
                    .await;
                let _ = adapter.await;
            }
            None
        }
        Err(error) => Some((reply, error)),
    };
    let closed = app.close().await.map_err(failed);
    crate::sync::lock(&sessions).remove(&id);
    done.send_replace(Some(closed));
    if let Some((reply, error)) = rejected {
        let _ = reply.reject(error);
    }
}

async fn open(
    settings: &Settings,
    servers: Vec<McpServer>,
    stop: &CancellationToken,
) -> acp::Result<Application> {
    let mut app = Application::open(settings, settings.initial_authentication())
        .await
        .map_err(
            |error| match error.downcast_ref::<roomkit::RoomKitError>() {
                Some(roomkit::RoomKitError::RoomNotFound(room)) => {
                    Error::session_not_found(SessionId::new(room.as_str())).into()
                }
                _ => failed(error),
            },
        )?;
    if let Err(error) = prepare(&mut app, settings, servers, stop).await {
        let _ = app.close().await;
        return Err(error);
    }
    Ok(app)
}

fn settings(
    cli: &mut Cli,
    request: &NewSessionRequest,
    opening: &Opening,
) -> acp::Result<Settings> {
    if !request.cwd.is_absolute() || !request.cwd.is_dir() {
        return Err(invalid(
            "cwd must be an absolute path to an existing directory",
        ));
    }
    if !request.additional_directories.is_empty() {
        return Err(invalid("Additional workspace roots are unsupported"));
    }
    if let Opening::Load(id, _) = opening {
        if !crate::config::valid_session_name(&id.0) {
            return Err(Error::session_not_found(id.clone()).into());
        }
        cli.session = Some(id.0.to_string());
    }
    cli.workspace.clone_from(&request.cwd);
    let mut settings = Settings::load(cli).map_err(failed)?;
    crate::remote::pool::settings::apply(cli, &mut settings).map_err(failed)?;
    if let Opening::Load(id, _) = opening {
        let project = crate::storage::project_directory(&settings.state_dir, &settings.workspace);
        if !project.try_exists().map_err(failed)? {
            return Err(Error::session_not_found(id.clone()).into());
        }
    }
    Ok(settings)
}

async fn prepare(
    app: &mut Application,
    settings: &Settings,
    servers: Vec<McpServer>,
    stop: &CancellationToken,
) -> acp::Result<()> {
    // Before the editor's MCP servers start: signing in opens a new connection.
    if app.view.submission_error.is_some()
        && let Some(reason) = app.profiles.missing_sign_in(&app.view.agent).await
    {
        return Err(super::sign_in_required(&reason));
    }
    if !servers.is_empty() {
        app.profiles
            .mcp_service
            .connect_session(app.view.room.as_str(), &settings.workspace, servers, stop)
            .await
            .map_err(failed)?;
        app.profiles.settle(&app.kit, &mut app.view).await;
    }
    if let Some(error) = &app.view.submission_error {
        return Err(failed(error));
    }
    app.session().snapshot().await.map_err(failed)?;
    Ok(())
}
