//! Entries reached by path, below a directory that its open handle pins.
//!
//! Windows refuses to rename or remove a directory while a handle that does
//! not share its deletion is open on it, or on anything below it. The handle
//! is opened on the directory itself, never on what a link names, and checked
//! before a path below it is used.

use super::{Access, Kind, Open};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
/// Open a link itself, not what it names.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// Without it, a directory cannot be opened.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// Only an administrator, or anyone in developer mode, can create a link.
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

#[derive(Debug)]
pub(super) struct Handle {
    path: PathBuf,
    /// Pins the directory.
    open: File,
}

/// Create `path` and what is missing above it. The state folder is in the
/// user's own profile, which Windows closes to other users.
pub(crate) fn create_private(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}

/// Open the final component itself, never what it links to.
pub(in crate::storage) fn no_follow(options: &mut OpenOptions) -> &mut OpenOptions {
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
}

/// Whether `file` has one name only.
pub(crate) fn single_link(file: &File) -> io::Result<bool> {
    Ok(winapi_util::file::information(file)?.number_of_links() == 1)
}

pub(super) fn root(path: &Path) -> io::Result<Handle> {
    let open = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    // A link to a directory, a junction included, is not a directory here.
    if !open.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let path = path.to_owned();
    Ok(Handle { path, open })
}

/// The top of an absolute path, and what is below it.
pub(super) fn split(path: &Path) -> io::Result<(&Path, &Path)> {
    let mut parts = path.components();
    match (parts.next(), parts.next()) {
        (Some(Component::Prefix(_)), Some(Component::RootDir)) => {}
        _ => return Err(io::Error::other("Expected an absolute path")),
    }
    let below = parts.as_path();
    let top = path.ancestors().last().unwrap_or(path);
    Ok((top, below))
}

/// A colon names a stream of a file, and Windows drops a final dot or space:
/// both would name another entry than the one written.
pub(super) fn plain_name(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    !bytes.contains(&b':') && !bytes.ends_with(b".") && !bytes.ends_with(b" ")
}

fn kind(file_type: fs::FileType) -> Kind {
    if file_type.is_file() {
        Kind::File
    } else if file_type.is_dir() {
        Kind::Directory
    } else if file_type.is_symlink() {
        Kind::Link
    } else {
        Kind::Other
    }
}

impl Handle {
    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            path: self.path.clone(),
            open: self.open.try_clone()?,
        })
    }

    pub(super) fn child(&self, name: &OsStr, create: Option<Access>) -> io::Result<Self> {
        let path = self.path.join(name);
        if create.is_some() {
            match fs::create_dir(&path) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        root(&path)
    }

    pub(super) fn file(&self, name: &OsStr, open: Open, _: Access) -> io::Result<File> {
        let mut options = File::options();
        match open {
            Open::Read => options.read(true),
            Open::Write => options.read(true).write(true).create(true).truncate(false),
            Open::New => options.write(true).create_new(true),
        };
        no_follow(&mut options).open(self.path.join(name))
    }

    pub(super) fn entries(&self) -> io::Result<Vec<(OsString, Kind)>> {
        fs::read_dir(&self.path)?
            .map(|entry| {
                let entry = entry?;
                Ok((entry.file_name(), kind(entry.file_type()?)))
            })
            .collect()
    }

    pub(super) fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        Ok(kind(
            fs::symlink_metadata(self.path.join(name))?.file_type(),
        ))
    }

    pub(super) fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        let path = self.path.join(name);
        // A link to a directory is removed as a directory.
        fs::remove_file(&path).or_else(|error| match self.kind(name) {
            Ok(Kind::Link) => fs::remove_dir(&path),
            _ => Err(error),
        })
    }

    pub(super) fn remove_dir(&self, name: &OsStr) -> io::Result<()> {
        if self.kind(name)? != Kind::Directory {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        fs::remove_dir(self.path.join(name))?;
        // Its lock file goes with it.
        let _ = fs::remove_file(lock_path(&self.path.join(name)));
        Ok(())
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        fs::rename(self.path.join(from), self.path.join(to))
    }

    pub(super) fn symlink(&self, target: &Path, name: &OsStr) -> io::Result<()> {
        let link = self.path.join(name);
        match std::os::windows::fs::symlink_file(target, &link) {
            Err(e) if e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => {
                let mut named = self.path.clone();
                for part in target.components() {
                    match part {
                        Component::ParentDir => drop(named.pop()),
                        part => named.push(part),
                    }
                }
                fs::hard_link(named, link)
            }
            created => created,
        }
    }

    pub(super) fn holds(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        let entry = self.file(name, Open::Read, Access::Shared)?;
        let (entry, open) = (
            winapi_util::file::information(&entry)?,
            winapi_util::file::information(file)?,
        );
        Ok(entry.file_index() == open.file_index()
            && entry.volume_serial_number() == open.volume_serial_number())
    }

    pub(super) fn is_own(&self) -> io::Result<bool> {
        Ok(true)
    }

    /// The parent's access rights decide; the caller chose a private parent.
    pub(super) fn is_private(&self) -> io::Result<bool> {
        Ok(true)
    }

    pub(super) fn make_private(&self) -> io::Result<()> {
        Ok(())
    }

    /// A file beside the directory: Windows locks files only.
    pub(super) fn lock_file(&self) -> io::Result<File> {
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        no_follow(&mut options).open(lock_path(&self.path))
    }
}

fn lock_path(directory: &Path) -> PathBuf {
    let mut path = directory.as_os_str().to_owned();
    path.push(".lock");
    path.into()
}
