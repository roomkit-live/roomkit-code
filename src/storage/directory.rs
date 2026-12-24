//! Directory-relative operations under a trusted root. A directory is held
//! open while its entries are used, and no link is followed on the way.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    path::{Component, Path},
};

#[cfg(unix)]
#[path = "directory/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "directory/windows.rs"]
mod platform;

pub(super) use platform::no_follow;
pub(crate) use platform::{create_private, single_link};

/// An open directory. On Unix its entries are reached through its descriptor.
/// Windows reaches them by path: the open handle keeps anyone from renaming
/// or replacing the directory, and so every directory above it.
#[derive(Debug)]
pub(crate) struct Dir(platform::Handle);

/// Who can read a directory created by [`Dir::child`]. Windows gives it the
/// access rights of its parent.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Access {
    Private,
    Shared,
}

/// How [`Dir::file`] opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Open {
    Read,
    /// To read and write, created when missing.
    Write,
    /// To write a file that must not exist.
    New,
}

/// What an entry is, without following a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Directory,
    Link,
    /// A FIFO, a socket, a device.
    Other,
}

/// Open the configured root itself without following its final component.
pub(crate) fn root(path: &Path) -> io::Result<Dir> {
    // A trailing slash or "/." would make the kernel follow a directory
    // link before refusing the final component.
    platform::root(path.components().as_path()).map(Dir)
}

/// Open a previously resolved directory, walking each component without
/// following links. Keep the returned handle across operations on its entries.
pub(crate) fn open(path: &Path) -> io::Result<Dir> {
    let (top, below) = platform::split(path)?;
    Dir(platform::root(top)?).descend(below, false)
}

fn checked(name: &OsStr) -> io::Result<&OsStr> {
    if Path::new(name).file_name() == Some(name) && platform::plain_name(name) {
        Ok(name)
    } else {
        Err(io::Error::other("Invalid entry name"))
    }
}

impl Dir {
    /// The directory at `path` below this one, each component created when
    /// missing if `create`.
    pub(crate) fn descend(&self, path: &Path, create: bool) -> io::Result<Self> {
        let mut dir = Self(self.0.try_clone()?);
        for component in path.components() {
            let Component::Normal(name) = component else {
                return Err(io::Error::other("Invalid directory component"));
            };
            dir = dir.child(name, create.then_some(Access::Shared))?;
        }
        Ok(dir)
    }

    pub(crate) fn child(&self, name: &OsStr, create: Option<Access>) -> io::Result<Self> {
        self.0.child(checked(name)?, create).map(Self)
    }

    /// Open a regular file. Any truncation must happen on the checked handle
    /// after this call.
    pub(crate) fn file(&self, name: &OsStr, open: Open) -> io::Result<File> {
        self.checked_file(name, open, Access::Shared)
    }

    pub(super) fn private_file(&self, name: &OsStr, open: Open) -> io::Result<File> {
        self.checked_file(name, open, Access::Private)
    }

    fn checked_file(&self, name: &OsStr, open: Open, access: Access) -> io::Result<File> {
        let file = self.0.file(checked(name)?, open, access)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Expected a regular file"));
        }
        Ok(file)
    }

    /// The name and kind of every entry, in no order.
    pub(crate) fn entries(&self) -> io::Result<Vec<(OsString, Kind)>> {
        self.0.entries()
    }

    pub(crate) fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        self.0.kind(checked(name)?)
    }

    /// Remove a file or a link, never what the link names.
    pub(crate) fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        self.0.remove_file(checked(name)?)
    }

    pub(crate) fn remove_dir(&self, name: &OsStr) -> io::Result<()> {
        self.0.remove_dir(checked(name)?)
    }

    /// Rename an entry, replacing `to` whole when it exists.
    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.0.rename(checked(from)?, checked(to)?)
    }

    /// Create the link `name` to the file `target`, a path relative to this
    /// directory. Windows lets few users create one: it is then another name
    /// of the same file.
    pub(crate) fn symlink(&self, target: &Path, name: &OsStr) -> io::Result<()> {
        self.0.symlink(target, checked(name)?)
    }

    /// Whether the entry `name` is still the open `file`.
    pub(crate) fn holds(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        self.0.holds(checked(name)?, file)
    }

    /// Whether the current user owns the directory. Windows is not asked: the
    /// folders this is used in are the user's own there.
    pub(crate) fn is_own(&self) -> io::Result<bool> {
        self.0.is_own()
    }

    /// Whether other users are kept out of the directory.
    pub(crate) fn is_private(&self) -> io::Result<bool> {
        self.0.is_private()
    }

    pub(super) fn make_private(&self) -> io::Result<()> {
        self.0.make_private()
    }

    /// Hold the directory with others who use it, until the lease is dropped.
    pub(crate) fn share(&self) -> io::Result<super::FileLease> {
        super::FileLease::shared(self.0.lock_file()?)
    }

    /// Hold the directory alone, or fail while another uses it.
    pub(crate) fn reserve(&self) -> io::Result<super::FileLease> {
        super::FileLease::exclusive(self.0.lock_file()?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture failures should stop the test")]
    use super::*;

    fn resolved(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dunce::canonicalize(dir.path()).unwrap()
    }

    #[test]
    fn entries_are_created_replaced_and_removed_below_an_open_directory() {
        let temp = tempfile::tempdir().unwrap();
        let top = open(&resolved(&temp)).unwrap();
        assert_eq!(
            top.child("absent".as_ref(), None).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let dir = top.descend(Path::new("a/b"), true).unwrap();
        for (name, text) in [("new", "second"), ("kept", "first")] {
            std::fs::write(temp.path().join("a/b").join(name), text).unwrap();
        }
        let kept = dir.file("kept".as_ref(), Open::Read).unwrap();
        assert!(dir.holds("kept".as_ref(), &kept).unwrap());
        assert!(!dir.holds("new".as_ref(), &kept).unwrap());
        assert!(single_link(&kept).unwrap());
        dir.rename("new".as_ref(), "kept".as_ref()).unwrap();
        assert!(!dir.holds("kept".as_ref(), &kept).unwrap());
        assert_eq!(dir.entries().unwrap(), [("kept".into(), Kind::File)]);
        assert!(dir.file("kept".as_ref(), Open::New).is_err());
        dir.remove_file("kept".as_ref()).unwrap();
        assert_eq!(
            dir.kind("kept".as_ref()).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        drop(dir);
        let above = top.child("a".as_ref(), None).unwrap();
        assert_eq!(above.kind("b".as_ref()).unwrap(), Kind::Directory);
        above.remove_dir("b".as_ref()).unwrap();
        assert!(above.entries().unwrap().is_empty());
    }

    #[test]
    fn names_that_reach_elsewhere_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let top = open(&resolved(&temp)).unwrap();
        for name in ["", ".", "..", "a/b", "a/"] {
            assert!(top.child(name.as_ref(), Some(Access::Shared)).is_err());
            assert!(top.file(name.as_ref(), Open::Write).is_err(), "{name}");
        }
        assert!(top.descend(Path::new("../x"), true).is_err());
        assert!(open(Path::new("relative")).is_err());
        #[cfg(windows)]
        for name in [r"a\b", "a:stream", "a.", "a ", "C:"] {
            assert!(top.file(name.as_ref(), Open::Write).is_err(), "{name}");
        }
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_directory_in_use_is_not_reserved() {
        let temp = tempfile::tempdir().unwrap();
        let top = open(&resolved(&temp)).unwrap();
        let access = Some(Access::Private);
        let one = top.child("one".as_ref(), access).unwrap();
        let used = one.share().unwrap();
        let also = one.share().unwrap();
        let other = top.child("one".as_ref(), access).unwrap();
        assert_eq!(
            other.reserve().err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        drop((used, also));
        let alone = other.reserve().unwrap();
        assert!(one.share().is_err());
        drop((one, other));
        // Whoever holds it alone can remove it.
        top.remove_dir("one".as_ref()).unwrap();
        drop(alone);
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    /// Whether this system let the test create a link.
    fn linked(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        // Unlike a link, anyone can create a junction.
        #[cfg(windows)]
        return std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .is_ok_and(|made| made.status.success());
    }

    #[test]
    fn a_link_to_a_directory_is_never_followed() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("kept"), "").unwrap();
        assert!(linked(outside.path(), &temp.path().join("link")));
        let path = resolved(&temp);
        let top = open(&path).unwrap();
        assert_eq!(top.kind("link".as_ref()).unwrap(), Kind::Link);
        assert!(top.child("link".as_ref(), None).is_err());
        assert!(top.child("link".as_ref(), Some(Access::Shared)).is_err());
        assert!(top.descend(Path::new("link/below"), true).is_err());
        assert!(open(&path.join("link")).is_err());
        assert!(root(&path.join("link/.")).is_err());
        assert!(top.remove_dir("link".as_ref()).is_err());
        top.remove_file("link".as_ref()).unwrap();
        assert!(top.entries().unwrap().is_empty());
        assert!(outside.path().join("kept").exists());
    }
}
