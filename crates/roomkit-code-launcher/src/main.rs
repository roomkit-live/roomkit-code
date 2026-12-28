//! What the Windows Start menu opens. `roomkit-code.exe` is a console program,
//! for the terminal: opened from an icon, it would show a console behind its
//! window. This one has none, and starts it with a hidden one, which the
//! commands of an agent use in turn.
//!
//! The program beside it is looked up at each start: updates replace it.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let program = std::env::current_exe()?.with_file_name("roomkit-code.exe");
    let mut command = Command::new(program);
    // A folder dropped on the icon is the project.
    match std::env::args_os().nth(1) {
        Some(project) => command.arg("--gui").arg(project),
        None => command.arg("--choose-project"),
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Only Windows needs this program: run roomkit-code --gui.");
    std::process::exit(1);
}
