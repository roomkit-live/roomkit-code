//! Directory-relative operations under a trusted root.
use rustix::fs::{self, Mode, OFlags};
use std::{
    fs::File,
    io,
    path::{Component, Path},
};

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
        if create {
            match fs::mkdirat(&dir, name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        dir = fs::openat(&dir, name, flags, Mode::empty())?.into();
    }
    Ok(dir)
}

/// Open a regular file under an already open parent. Any truncation must
/// happen on the checked handle after this call.
pub(crate) fn file(parent: &File, name: &std::ffi::OsStr, flags: OFlags) -> io::Result<File> {
    if Path::new(name).file_name() != Some(name) {
        return Err(io::Error::other("Invalid file name"));
    }
    let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file: File = fs::openat(parent, name, flags, Mode::from_raw_mode(0o644))?.into();
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    Ok(file)
}
