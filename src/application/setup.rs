//! `--setup`: the terminal's setup screens alone, then an exit status.
//!
//! An ACP editor starts them to sign the person in, by adding the option to
//! its own launch, and reads the status: success once new conversations open
//! with an agent that can ask its model.

use std::{io::IsTerminal, process::ExitCode};

use roomkit_tui::protocol::{Event, Rejection, Request};
use roomkit_tui_engine::{CommandHandler, CommandResult};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{config::Cli, sessions::Sessions};

/// The commands that connect a provider or choose a model.
const COMMANDS: [&str; 6] = [
    "setup",
    "providers",
    "agents",
    "model",
    "models",
    "downloads",
];

pub(crate) async fn run(cli: Cli) -> Result<ExitCode> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("--setup requires a terminal".into());
    }
    let settings = Settings::load(&alone(cli))?;
    let signals = signals::listen()?;
    let mut app = Application::open(&settings, settings.initial_authentication()).await?;
    if let Some(signal) = signals.received() {
        app.close().await?;
        return Ok(signal.exit_code());
    }
    present(&mut app.view);
    crate::diagnostics::report_panics(app.profiles.diagnostics.clone());
    let ready = CancellationToken::new();
    let returned = show(&app, settings, &ready, &signals).await;
    let outcome = if ready.is_cancelled() {
        Ok(())
    } else {
        // The person left. They may have signed in without choosing a model
        // again, or have had nothing to change.
        app.profiles.ready().await
    };
    let closed = app.close().await;
    let Some(returned) = returned else {
        // The view's thread may never end, and the runtime would wait for it.
        match signals.received() {
            Some(signal) => signal.exit(),
            None => std::process::exit(i32::from(outcome.is_err())),
        }
    };
    if let Some(signal) = signals.received() {
        closed?;
        return Ok(signal.exit_code());
    }
    returned?;
    closed?;
    Ok(match outcome {
        Ok(()) => {
            println!("RoomKit Code is set up.");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            crate::stderr::say(&format!("RoomKit Code is not set up. {reason}"));
            ExitCode::FAILURE
        }
    })
}

/// The launch without what else its options ask for: serving an editor, and
/// the workers of a group, which setting up does not wait for.
fn alone(cli: Cli) -> Cli {
    Cli {
        acp: false,
        local: true,
        remote_worker: None,
        executor_pool: None,
        ..cli
    }
}

/// Shows the screens until an agent is ready, the person leaves or a signal
/// ends them; then how the view and its host ended. None when the view did
/// not return.
async fn show(
    app: &Application,
    settings: Settings,
    ready: &CancellationToken,
    signals: &signals::Signals,
) -> Option<Result<()>> {
    let (client, host) = connection(QUEUE);
    let screens = Screens {
        inner: app.router(&settings.workspace),
        ready: ready.clone(),
    };
    // Without the application's lifecycle: no conversation starts here, for
    // the project's hooks to be told of.
    let session = LocalSession::new(app.kit.clone(), app.channel.clone(), app.view.clone());
    let adapter = tokio::spawn(session.run_with_commands(host, screens));
    let host = adapter.abort_handle();
    let renderers = crate::tool_views::renderers(&settings.workspace);
    let mut terminal = tokio::task::spawn_blocking(move || {
        roomkit_tui::run_with_options(client, renderers, settings.ui)
    });
    let returned = tokio::select! {
        returned = until_left(&mut terminal, &host, signals) => returned,
        () = ready.cancelled() => {
            // A view whose host closed returns and restores the terminal.
            host.abort();
            tokio::time::timeout(VIEW_RETURNS, &mut terminal).await.ok()
        }
    }?;
    Some(ended(returned, adapter.await))
}

fn ended(
    view: Returned,
    host: std::result::Result<
        std::result::Result<(), roomkit_tui_engine::AdapterError>,
        tokio::task::JoinError,
    >,
) -> Result<()> {
    view??;
    match host {
        // Closed above, or by a signal.
        Err(error) if error.is_cancelled() => Ok(()),
        host => Ok(host??),
    }
}

/// Reduces `view` to setting up: the commands for it, the one to begin with on
/// the welcome screen, and no message to an agent.
fn present(view: &mut SessionConfig) {
    view.commands
        .retain(|command| COMMANDS.contains(&command.name.as_str()));
    view.input_actions.clear();
    view.cycle_command = None;
    view.mode = None;
    // Without an agent the view already begins with its own `/setup`.
    let first = view.commands.iter().any(|command| command.name == "setup");
    let (label, help) = match &view.submission_error {
        Some(reason) => ("Reconnect your agent", reason.clone()),
        None => (
            "Your agent is ready",
            "Change its connection or model, or press Ctrl+D to leave.".into(),
        ),
    };
    for command in &mut view.commands {
        if command.name == "providers" {
            command.setup_label = (!first).then(|| label.into());
            if !first {
                command.description.clone_from(&help);
            }
        }
    }
    view.submission_error.get_or_insert_with(|| {
        "This window only sets up RoomKit Code. Press Ctrl+D to leave it.".into()
    });
}

/// The application's commands, until one leaves the view with an agent that
/// is ready.
struct Screens {
    inner: Sessions,
    ready: CancellationToken,
}

impl CommandHandler for Screens {
    fn subscribe(
        &self,
        current: SessionConfig,
    ) -> Option<tokio::sync::watch::Receiver<Vec<Event>>> {
        self.inner.subscribe(current)
    }

    fn allow_while_busy(&self, name: &str) -> bool {
        self.inner.allow_while_busy(name)
    }

    fn allow_form_while_busy(&self, name: &str) -> bool {
        self.inner.allow_form_while_busy(name)
    }

    async fn handle(
        &self,
        request: Request,
        current: SessionConfig,
    ) -> std::result::Result<CommandResult, Rejection> {
        let mut result = self.inner.handle(request, current).await?;
        if let CommandResult::Switch(view) = &mut result {
            if view.submission_error.is_none() {
                self.ready.cancel();
            }
            present(view);
        }
        Ok(result)
    }
}
