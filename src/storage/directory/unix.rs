//! Entries reached through a descriptor of their directory.

use super::{Access, Kind, Open};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Debug)]
pub(super) struct Handle(File);

/// Create `path` and what is missing above it, for the current user only.
pub(crate) fn create_private(path: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Open the final component itself, never what it links to, and never wait
/// on a FIFO. A file it creates is private.
pub(in crate::storage) fn no_follow(options: &mut OpenOptions) -> &mut OpenOptions {
    options
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
}

/// Whether `file` has one name only.
pub(crate) fn single_link(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.nlink() == 1)
}

pub(super) fn root(path: &Path) -> io::Result<Handle> {
    Ok(Handle(fs::open(path, DIRECTORY, Mode::empty())?.into()))
}

/// The top of an absolute path, and what is below it.
pub(super) fn split(path: &Path) -> io::Result<(&Path, &Path)> {
    let below = path.strip_prefix("/").map_err(io::Error::other)?;
    Ok((Path::new("/"), below))
}

pub(super) fn plain_name(_: &OsStr) -> bool {
    true
}

fn mode(access: Access, private: u16, shared: u16) -> Mode {
    Mode::from_raw_mode(match access {
        Access::Private => private,
        Access::Shared => shared,
    } as _)
}

fn kind(file_type: FileType) -> Kind {
    match file_type {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Directory,
        FileType::Symlink => Kind::Link,
        _ => Kind::Other,
    }
}

impl Handle {
    pub(super) fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(super) fn child(&self, name: &OsStr, create: Option<Access>) -> io::Result<Self> {
        if let Some(access) = create {
            match fs::mkdirat(&self.0, name, mode(access, 0o700, 0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let child = fs::openat(&self.0, name, DIRECTORY, Mode::empty())?;
        Ok(Self(child.into()))
    }

    pub(super) fn file(&self, name: &OsStr, open: Open, access: Access) -> io::Result<File> {
        let flags = match open {
            Open::Read => OFlags::RDONLY,
            Open::Write => OFlags::RDWR | OFlags::CREATE,
            Open::New => OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
        } | OFlags::NOFOLLOW
            | OFlags::NONBLOCK
            | OFlags::CLOEXEC;
        Ok(fs::openat(&self.0, name, flags, mode(access, 0o600, 0o644))?.into())
    }

    pub(super) fn entries(&self) -> io::Result<Vec<(OsString, Kind)>> {
        let mut found = Vec::new();
        for entry in fs::Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            // Some file systems leave the kind out of the listing.
            let kind = match entry.file_type() {
                FileType::Unknown => match self.kind(name) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    kind => kind?,
                },
                known => kind(known),
            };
            found.push((name.to_owned(), kind));
        }
        Ok(found)
    }

    pub(super) fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        let stat = fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(kind(FileType::from_raw_mode(stat.st_mode)))
    }

    pub(super) fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    pub(super) fn remove_dir(&self, name: &OsStr) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        Ok(fs::renameat(&self.0, from, &self.0, to)?)
    }

    pub(super) fn symlink(&self, target: &Path, name: &OsStr) -> io::Result<()> {
        Ok(fs::symlinkat(target, &self.0, name)?)
    }

    pub(super) fn holds(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        let entry = fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let open = fs::fstat(file)?;
        Ok(entry.st_ino == open.st_ino && entry.st_dev == open.st_dev)
    }

    pub(super) fn is_own(&self) -> io::Result<bool> {
        Ok(self.0.metadata()?.uid() == rustix::process::geteuid().as_raw())
    }

    pub(super) fn is_private(&self) -> io::Result<bool> {
        Ok(self.0.metadata()?.mode() & 0o077 == 0)
    }

    pub(super) fn make_private(&self) -> io::Result<()> {
        self.0
            .set_permissions(std::fs::Permissions::from_mode(0o700))
    }

    /// The directory itself: a lock on it leaves no file behind.
    pub(super) fn lock_file(&self) -> io::Result<File> {
        self.0.try_clone()
    }
}
