//! Directory-relative operations under a trusted root.
use rustix::fs::{self, Mode, OFlags};
use std::{
    fs::File,
    io,
    path::{Component, Path},
};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// Open the configured root itself without following its final component.
pub(crate) fn root(path: &Path) -> io::Result<File> {
    // A trailing slash or "/." would make the kernel follow a directory
    // link before applying NOFOLLOW to the final component.
    Ok(fs::open(path.components().as_path(), DIRECTORY, Mode::empty())?.into())
}

/// Open a previously resolved directory, walking each component without
/// following links. Keep the returned handle across operations on its entries.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let relative = path.strip_prefix("/").map_err(io::Error::other)?;
    descend(&File::open("/")?, relative, false)
}

pub(crate) fn descend(root: &File, path: &Path, create: bool) -> io::Result<File> {
    let mut dir = root.try_clone()?;
    for component in path.components() {
        let Component::Normal(name) = component else {
            return Err(io::Error::other("Invalid directory component"));
        };
        dir = child(&dir, name, create.then(|| Mode::from_raw_mode(0o755)))?;
    }
    Ok(dir)
}

pub(crate) fn child(
    parent: &File,
    name: &std::ffi::OsStr,
    create: Option<Mode>,
) -> io::Result<File> {
    if Path::new(name).file_name() != Some(name) {
        return Err(io::Error::other("Invalid directory name"));
    }
    if let Some(mode) = create {
        match fs::mkdirat(parent, name, mode) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(fs::openat(parent, name, DIRECTORY, Mode::empty())?.into())
}

/// Open a regular file under an already open parent. Any truncation must
/// happen on the checked handle after this call.
pub(crate) fn file(parent: &File, name: &std::ffi::OsStr, flags: OFlags) -> io::Result<File> {
    file_with_mode(parent, name, flags, Mode::from_raw_mode(0o644))
}

pub(super) fn file_with_mode(
    parent: &File,
    name: &std::ffi::OsStr,
    flags: OFlags,
    mode: Mode,
) -> io::Result<File> {
    if Path::new(name).file_name() != Some(name) {
        return Err(io::Error::other("Invalid file name"));
    }
    let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file: File = fs::openat(parent, name, flags, mode)?.into();
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    Ok(file)
}
