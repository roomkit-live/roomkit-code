//! Without developer mode, Windows creates no symbolic link: the command is a
//! hard link to its version's file, which tells the current version, and
//! `previous` is a file with the name of the other one.
use super::{ROOT, Result};
use crate::{resolve::Resolve, storage};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    path::{Component, Path, PathBuf},
};

pub const COMMAND: &str = "roomkit-code.exe";

/// The bin directory and the version that `exe` was installed as.
pub(super) fn installed(exe: &Path) -> Option<(PathBuf, OsString)> {
    let exe = exe.resolved().ok()?;
    let bin = exe.parent()?;
    let version = current(bin).ok()?;
    (identity(&exe).ok()? == identity(&bin.join(COMMAND)).ok()?)
        .then(|| (bin.to_path_buf(), version))
}

pub(super) fn managed(bin: &Path) -> bool {
    current(bin).is_ok()
}

pub(super) fn current(bin: &Path) -> Result<OsString> {
    let command = identity(&bin.join(COMMAND))?;
    for version in fs::read_dir(versions(bin))? {
        let version = version?;
        if identity(&version.path().join(COMMAND)).is_ok_and(|file| file == command) {
            return Ok(version.file_name());
        }
    }
    Err("roomkit-code.exe is none of the installed versions".into())
}

pub(super) fn previous(bin: &Path) -> Result<OsString> {
    let name = storage::read_regular(&bin.join(ROOT).join("previous"), 256)?;
    let name = String::from_utf8(name)?;
    let mut parts = Path::new(&name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(name.into()),
        _ => Err("Invalid managed installation pointer".into()),
    }
}

pub(super) fn set_current(bin: &Path, version: &OsStr) -> Result<()> {
    let next = bin
        .join(ROOT)
        .join(format!(".link-{}", uuid::Uuid::new_v4()));
    fs::hard_link(versions(bin).join(version).join(COMMAND), &next)?;
    let replaced = replace(&next, &bin.join(COMMAND), &versions(bin));
    if replaced.is_err() {
        let _ = fs::remove_file(&next);
    }
    Ok(replaced?)
}

pub(super) fn set_previous(bin: &Path, version: &OsStr) -> Result<()> {
    let name = version
        .to_str()
        .ok_or("Invalid managed version directory")?;
    Ok(storage::write_atomic(
        &bin.join(ROOT).join("previous"),
        name.as_bytes(),
    )?)
}

/// Windows runs a program by its extension.
pub(super) fn executable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// NTFS journals its directories, and std cannot flush one.
pub(super) fn sync(_: &Path) -> io::Result<()> {
    Ok(())
}

fn versions(bin: &Path) -> PathBuf {
    bin.join(ROOT).join("versions")
}

/// What tells that two names are the same file.
fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let file = storage::open_regular(path, File::options().read(true))?;
    let file = winapi_util::file::information(&file)?;
    Ok((file.volume_serial_number(), file.file_index()))
}

/// Put `next` at `command`, which may be running. Where Windows refuses to
/// replace its file, it still lets it be renamed: the file goes to a
/// directory of `versions`, which a later update removes.
fn replace(next: &Path, command: &Path, versions: &Path) -> io::Result<()> {
    if fs::rename(next, command).is_ok() {
        return Ok(());
    }
    let aside = versions.join(format!(".replaced-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&aside)?;
    let aside = aside.join("replaced");
    fs::rename(command, &aside)?;
    fs::rename(next, command).inspect_err(|_| {
        let _ = fs::rename(&aside, command);
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The file of a running program that has no other name is not replaced:
    /// it is moved.
    #[test]
    fn a_running_program_with_one_name_is_moved_aside() {
        let temp = tempfile::tempdir().unwrap();
        let versions = versions(temp.path());
        fs::create_dir_all(&versions).unwrap();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let command = temp.path().join(COMMAND);
        fs::copy(system.join("findstr.exe"), &command).unwrap();
        let mut running = std::process::Command::new(&command)
            .arg("text")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let next = temp.path().join("next");
        fs::write(&next, "next").unwrap();
        assert!(fs::rename(&next, &command).is_err());
        replace(&next, &command, &versions).unwrap();
        assert_eq!(fs::read(&command).unwrap(), b"next");
        assert!(running.try_wait().unwrap().is_none());
        drop(running.stdin.take());
        running.wait().unwrap();
    }
}
