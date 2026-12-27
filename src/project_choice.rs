//! A desktop launch without a project: from an application's icon, which gives
//! no folder. The desktop edition asks for one in a window of its own, then
//! this process becomes the regular launch of that folder.

#[cfg(target_os = "macos")]
mod login;

use crate::config::Cli;
use clap::Parser;
use std::{
    ffi::OsString,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::Command,
};

const OPTION: &str = "--choose-project";

/// Whether this program is the one of a macOS application, as the disk image
/// installs it.
pub(crate) fn in_app_bundle() -> bool {
    // A link to the program lets a terminal start it by name.
    cfg!(target_os = "macos")
        && std::env::current_exe()
            .and_then(|program| program.canonicalize())
            .is_ok_and(|program| app_bundle(&program).is_some())
}

/// The application that holds `program`: `Name.app/Contents/MacOS/program`.
fn app_bundle(program: &Path) -> Option<&Path> {
    let contents = program.parent()?.parent()?;
    let app = contents.parent()?;
    (contents.ends_with("Contents") && app.extension()? == "app").then_some(app)
}

/// A desktop launch whose project is still to be chosen.
pub struct ProjectChoice {
    recent: Vec<PathBuf>,
    /// This launch's options, without the one that asks for the choice.
    options: Vec<OsString>,
    #[cfg(target_os = "macos")]
    login: login::Environment,
}

impl ProjectChoice {
    /// The choice this launch asks for: with `--choose-project`, or by a macOS
    /// application opened from the Finder. None for every other launch, and
    /// for a command line that the regular launch will refuse.
    pub fn requested() -> Option<Self> {
        let options: Vec<OsString> = std::env::args_os().skip(1).collect();
        let icon = options.is_empty() && !io::stdin().is_terminal() && in_app_bundle();
        if !icon && !options.iter().any(|option| option == OPTION) {
            return None;
        }
        let cli = Cli::try_parse().ok()?;
        let state = cli.state_dir.or_else(crate::config::default_state_dir)?;
        Some(Self {
            recent: crate::recent_projects::list(&state),
            options: options
                .into_iter()
                .filter(|option| option != OPTION)
                .collect(),
            #[cfg(target_os = "macos")]
            login: login::Environment::read(),
        })
    }

    /// The folders opened last that still exist, the latest first.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// Open `project` in the desktop window, in place of this process.
    /// Returns only with the error that prevented it, or on Windows, where
    /// another process takes over, once that one has started.
    pub fn open(self, project: &Path) -> io::Result<()> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("--gui")
            .args(&self.options)
            .arg(project)
            .current_dir(project);
        #[cfg(target_os = "macos")]
        command.envs(self.login.variables());
        #[cfg(unix)]
        return Err(std::os::unix::process::CommandExt::exec(&mut command));
        #[cfg(not(unix))]
        command.spawn().map(drop)
    }
}

/// Write this process's environment for [`login`], which reads it from a shell.
#[cfg(target_os = "macos")]
pub(crate) fn print_environment(mark: &str) -> io::Result<()> {
    login::print(mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_application_is_told_by_its_folders() {
        let of = |path: &'static str| app_bundle(Path::new(path));
        assert_eq!(
            of("/Applications/RoomKit Code.app/Contents/MacOS/roomkit-code"),
            Some(Path::new("/Applications/RoomKit Code.app"))
        );
        assert_eq!(of("/Users/me/.local/bin/roomkit-code"), None);
        assert_eq!(of("/work/Contents/MacOS/roomkit-code"), None);
        assert_eq!(of("roomkit-code"), None);
    }
}
