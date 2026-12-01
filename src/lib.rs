//! RoomKit's development application: configuration and assembly live here.

mod accounts;
mod agent;
mod application;
mod ask_user;
mod background;
mod branding;
mod command_env;
mod compaction;
mod config;
mod delegation;
mod diagnostics;
mod digest;
mod docs;
mod exit_summary;
mod files;
mod herdr;
mod hooks;
mod http_client;
mod images;
mod instructions;
mod local_models;
mod logo;
mod messages;
mod names;
mod panel_action;
mod permissions;
mod plans;
mod processes;
mod profiles;
mod project_memory;
mod providers;
mod remote;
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
mod tool_views;
mod turn_ends;
mod updates;

use clap::Parser;
use std::{error::Error, io::IsTerminal, process::ExitCode};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Application-owned presentations shared by the terminal and native views.
pub type ToolPresentations =
    std::collections::BTreeMap<&'static str, Box<dyn roomkit_tui::render::ToolRenderer>>;

/// Native frontend entry point. It runs on the main thread and returns when its window closes.
pub type DesktopView =
    fn(roomkit_tui::Client, roomkit_tui::SessionObserver, ToolPresentations) -> std::io::Result<()>;

/// Run RoomKit Code with its regular command line and an optional desktop frontend.
#[tokio::main]
pub async fn run(desktop: Option<DesktopView>) -> ExitCode {
    match launch(desktop).await {
        Ok(code) => code,
        Err(error) => {
            stderr::say(&format!("roomkit-code: {error}"));
            ExitCode::FAILURE
        }
    }
}

async fn launch(desktop: Option<DesktopView>) -> Result<ExitCode> {
    let cli = config::Cli::parse();
    if updates::cli(&cli).await? {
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
    if cli.gui {
        let view = desktop.ok_or("This build provides the terminal interface. Run make gui to build the desktop edition.")?;
        return application::run(settings, Some(view)).await;
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("Interactive mode requires a terminal; use --help for options".into());
    }
    application::run(settings, None).await
}
