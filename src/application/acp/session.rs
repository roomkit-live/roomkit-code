//! One application, host connection and tool lifetime per ACP session.

use super::*;
use crate::{application::Application, config::Settings};
use roomkit_tui::connection;

pub(super) async fn serve(
    mut cli: Cli,
    request: NewSessionRequest,
    reply: Responder<NewSessionResponse>,
    peer: Peer,
    sessions: Arc<Sessions>,
    stop: CancellationToken,
) {
    let settings = match settings(&mut cli, &request) {
        Ok(settings) => settings,
        Err(error) => {
            let _ = reply.respond_with_error(error);
            return;
        }
    };
    let mut app = match Application::open(&settings, settings.initial_authentication()).await {
        Ok(app) => app,
        Err(error) => {
            let _ = reply.respond_with_error(failed(error));
            return;
        }
    };
    if let Err(error) = prepare(&mut app, &settings, request.mcp_servers, &stop).await {
        let _ = app.close().await;
        let _ = reply.respond_with_error(error);
        return;
    }
    let id = SessionId::new(app.view.room.to_string());
    let (input, rx) = mpsc::channel(32);
    let (done, closed) = watch::channel(None);
    crate::sync::lock(&sessions).insert(id.clone(), Session { input, closed });
    let (client, host) = connection(super::super::QUEUE);
    let adapter = tokio::spawn(
        app.session()
            .run_with_commands(host, app.router(&settings.workspace)),
    );
    let driver = turn::Driver::new(&app, client, peer, id.clone());
    if reply.respond(NewSessionResponse::new(id.clone())).is_ok() {
        driver.serve(rx, &stop, &app).await;
    } else {
        drop(driver);
    }
    let _ = adapter.await;
    let closed = app.close().await.map_err(failed);
    done.send_replace(Some(closed));
    crate::sync::lock(&sessions).remove(&id);
}

fn settings(cli: &mut Cli, request: &NewSessionRequest) -> acp::Result<Settings> {
    if !request.cwd.is_absolute() || !request.cwd.is_dir() {
        return Err(invalid(
            "cwd must be an absolute path to an existing directory",
        ));
    }
    if !request.additional_directories.is_empty() {
        return Err(invalid("Additional workspace roots are unsupported"));
    }
    cli.workspace.clone_from(&request.cwd);
    let mut settings = Settings::load(cli).map_err(failed)?;
    crate::remote::pool::settings::apply(cli, &mut settings).map_err(failed)?;
    Ok(settings)
}

async fn prepare(
    app: &mut Application,
    settings: &Settings,
    servers: Vec<McpServer>,
    stop: &CancellationToken,
) -> acp::Result<()> {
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
