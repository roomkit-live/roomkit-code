//! The system's command that opens a page or a folder in its own application.

use std::process::{Command, Stdio};

/// The command, silent, still without what to open: its last argument.
pub(crate) fn command() -> Command {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        // Not `cmd /c start`, which would read a URL's `&` as its own.
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}
