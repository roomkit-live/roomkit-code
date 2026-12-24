//! Links: `current` and `previous` name a version, and the command goes
//! through `current`. A running program keeps the file it started from.
use super::{ROOT, Result};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
};

pub const COMMAND: &str = "roomkit-code";
const LINK: &str = ".roomkit-code/current/roomkit-code";

/// The bin directory and the version that `exe` was installed as.
pub(super) fn installed(exe: &Path) -> Option<(PathBuf, OsString)> {
    let exe = exe.canonicalize().ok()?;
    let version = exe.parent()?;
    let root = version.parent()?.parent()?;
    let bin = root.parent()?;
    (root.file_name()? == ROOT && managed(bin))
        .then(|| Some((bin.to_path_buf(), version.file_name()?.to_owned())))?
}

pub(super) fn managed(bin: &Path) -> bool {
    fs::read_link(bin.join(COMMAND)).is_ok_and(|link| link == Path::new(LINK))
}

pub(super) fn current(bin: &Path) -> Result<OsString> {
    version(bin, "current")
}

pub(super) fn previous(bin: &Path) -> Result<OsString> {
    version(bin, "previous")
}

pub(super) fn set_current(bin: &Path, version: &OsStr) -> Result<()> {
    point(bin, "current", version)?;
    if fs::symlink_metadata(bin.join(COMMAND)).is_err() {
        symlink(LINK, bin.join(COMMAND))?;
    }
    Ok(sync(bin)?)
}

pub(super) fn set_previous(bin: &Path, version: &OsStr) -> Result<()> {
    point(bin, "previous", version)
}

pub(super) fn executable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

pub(super) fn sync(directory: &Path) -> io::Result<()> {
    fs::File::open(directory)?.sync_all()
}

fn version(bin: &Path, pointer: &str) -> Result<OsString> {
    let link = fs::read_link(bin.join(ROOT).join(pointer))?;
    let mut parts = link.components();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Component::Normal(versions)), Some(Component::Normal(name)), None)
            if versions == "versions" =>
        {
            Ok(name.to_owned())
        }
        _ => Err("Invalid managed installation pointer".into()),
    }
}

fn point(bin: &Path, pointer: &str, version: &OsStr) -> Result<()> {
    let root = bin.join(ROOT);
    let temporary = root.join(format!(".link-{}", uuid::Uuid::new_v4()));
    symlink(Path::new("versions").join(version), &temporary)?;
    let moved = fs::rename(&temporary, root.join(pointer));
    if moved.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    moved?;
    Ok(sync(&root)?)
}
