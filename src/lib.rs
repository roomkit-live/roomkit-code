//! RoomKit's development application: configuration and assembly live here.

/// The accounts of [`accounts`], under one name on every system.
#[cfg(windows)]
extern crate roomkit_auth_windows as roomkit_auth;

mod accounts;
mod agent;
mod application;
mod ask_user;
mod background;
mod branding;
mod command_env;
mod compaction;
mod computer;
mod config;
mod delegation;
mod desktop;
mod diagnostics;
mod digest;
mod docs;
mod exit_summary;
mod file_access;
mod files;
mod herdr;
mod hooks;
mod http_client;
mod images;
mod instructions;
mod local_models;
mod logo;
mod machines;
mod messages;
pub use messages::is_session_correspondence;
mod names;
mod opener;
mod panel_action;
mod permissions;
pub use permissions::{PermissionSections, permission_sections};
mod plans;
mod processes;
mod profiles;
mod project_choice;
pub use project_choice::ProjectChoice;
mod project_memory;
pub use tool_catalog::agent_profile_tools;
mod providers;
mod recent_projects;
mod remote;
mod resolve;
mod services;
mod sessions;
mod shell;
mod stderr;
mod storage;
mod sync;
mod system_row;
#[cfg(test)]
mod testing;
mod timeouts;
mod tool_catalog;
mod tool_views;
mod turn_ends;
mod updates;
mod voice;

use clap::Parser;
use std::{error::Error, io::IsTerminal, process::ExitCode};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

pub use desktop::{
    DesktopHistoryView, DesktopProjectView, DesktopView, DesktopWorkspaceView, FileUpdates,
    HistoryLoader, HistoryRemoval, RemovalTicket, ToolPresentations,
};

/// Run RoomKit Code with its regular command line and an optional desktop frontend.
pub fn run(desktop: Option<DesktopView>) -> ExitCode {
    run_frontend(desktop.map(desktop::Desktop::View))
}

/// Run the normal CLI with a native frontend that can browse project conversations.
pub fn run_with_history(desktop: DesktopHistoryView) -> ExitCode {
    run_frontend(Some(desktop::Desktop::History(desktop)))
}

/// Run the normal CLI with project-scoped history management in the native window.
pub fn run_with_workspace(desktop: DesktopWorkspaceView) -> ExitCode {
    run_frontend(Some(desktop::Desktop::Workspace(desktop)))
}

/// Run the normal CLI with a native frontend that also receives the project root.
/// `alert` shows the error of a desktop launch that has no terminal to write it to.
pub fn run_with_project(desktop: DesktopProjectView, alert: fn(&str)) -> ExitCode {
    let reported = |error: &str| {
        let window = std::env::args_os().any(|option| option == "--gui");
        if window && !std::io::stderr().is_terminal() {
            alert(error);
        }
    };
    run_reporting(Some(desktop::Desktop::Project(desktop)), reported)
}

fn run_frontend(desktop: Option<desktop::Desktop>) -> ExitCode {
    run_reporting(desktop, |_| {})
}

#[tokio::main]
async fn run_reporting(desktop: Option<desktop::Desktop>, failed: impl Fn(&str)) -> ExitCode {
    match launch(desktop).await {
        Ok(code) => code,
        Err(error) => {
            stderr::say(&format!("roomkit-code: {error}"));
            failed(&error.to_string());
            ExitCode::FAILURE
        }
    }
}

async fn launch(desktop: Option<desktop::Desktop>) -> Result<ExitCode> {
    let cli = config::Cli::parse();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let Some(model) = cli.uzu_worker {
        // The control socket lives exactly as long as the desktop parent. Exit
        // this private process even if a native inference task is still blocked.
        match providers::uzu::worker::run(
            &model,
            cli.max_output_tokens,
            cli.context_window,
            cli.uzu_checkpoint_dir,
        )
        .await
        {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                stderr::say(&format!("Local inference worker: {error}"));
                std::process::exit(1)
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(mark) = &cli.print_environment {
        project_choice::print_environment(mark)?;
        return Ok(ExitCode::SUCCESS);
    }
    if updates::cli(&cli, desktop.is_some()).await? {
        return Ok(ExitCode::SUCCESS);
    }
    if cli.check_computer.is_some() {
        config::check_computer(&cli).await?;
        println!("Cua Driver responded to computer_list_windows.");
        return Ok(ExitCode::SUCCESS);
    }
    // First: an editor appends the option to its `--acp` launch.
    if cli.setup {
        return application::setup::run(cli).await;
    }
    if cli.acp {
        application::acp::run(cli).await?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut settings = config::Settings::load(&cli)?;
    let worker = remote::pool::settings::apply(&cli, &mut settings)?;
    if cli.check_config {
        println!("Launch configuration valid. Provider and agent profiles are loaded at startup.");
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(group) = settings.serve_pool.clone() {
        remote::serve(settings, &group, Some(&worker)).await?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(group) = &cli.serve_worker {
        remote::serve(settings, group, None).await?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(prompt) = application::headless::Prompt::from_cli(&cli)? {
        return application::headless::run(settings, prompt).await;
    }
    // The desktop edition asked for the project before it came here.
    if cli.gui || cli.choose_project {
        let view = desktop.ok_or("This build provides the terminal interface. Run make gui install from the source checkout to install the desktop edition.")?;
        return application::run(settings, Some(view)).await;
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("Interactive mode requires a terminal; use --help for options".into());
    }
    application::run(settings, None).await
}
