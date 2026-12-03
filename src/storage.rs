//! Shared project persistence and exclusive ownership of open conversations.

pub(crate) mod directory;
pub(crate) mod document;

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use fs2::FileExt;
use rustix::fs::{Mode, OFlags};

use crate::Result;

pub(crate) struct Storage {
    pub database: PathBuf,
    pub sessions: Arc<SessionLeases>,
}

/// Release the lock explicitly: a concurrently spawned child's transient
/// pre-exec duplicate must not keep the parent's open-file-description locked.
pub(crate) struct FileLease(File);

impl FileLease {
    pub fn shared(file: File) -> io::Result<Self> {
        FileExt::try_lock_shared(&file)?;
        Ok(Self(file))
    }

    pub fn exclusive(file: File) -> std::io::Result<Self> {
        FileExt::try_lock_exclusive(&file)?;
        Ok(Self(file))
    }

    /// Bounded wait for a short synchronous file transaction, never held over an await.
    pub fn exclusive_wait(file: File) -> io::Result<Self> {
        crate::sync::blocking(|| Self::wait_for_file(file))
    }

    fn wait_for_file(file: File) -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(Self(file)),
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Startup may briefly wait for another instance's schema/profile initialization.
    pub async fn exclusive_async(file: File) -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(Self(file)),
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for FileLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

pub(crate) fn project_directory(state_dir: &Path, workspace: &Path) -> PathBuf {
    state_dir.join("projects").join(crate::digest::sha256_hex(
        workspace.as_os_str().as_encoded_bytes(),
    ))
}

impl Storage {
    pub fn open(state_dir: &Path, workspace: &Path) -> Result<Self> {
        let directory = project_directory(state_dir, workspace);
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state_dir)?;
        let state = directory::root(state_dir)?;
        let mode = Some(Mode::from_raw_mode(0o700));
        let projects = directory::child(&state, "projects".as_ref(), mode)?;
        let project = directory::child(
            &projects,
            directory.file_name().ok_or("Missing project directory")?,
            mode,
        )?;
        project.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        let sessions = directory::child(&project, "session-locks".as_ref(), mode)?;
        sessions.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        let database = directory.join("history.sqlite3");
        directory::file_with_mode(
            &project,
            "history.sqlite3".as_ref(),
            OFlags::RDWR | OFlags::CREATE,
            Mode::from_raw_mode(0o600),
        )?;
        Ok(Self {
            database,
            sessions: Arc::new(SessionLeases {
                directory: sessions,
                leases: Mutex::new(Some(HashMap::new())),
            }),
        })
    }

    /// The lease an instance holds while it opens the project's store. One
    /// still held once the wait is over is said in words: the system's own
    /// error for it names no cause the person can act on.
    pub async fn initialization_lease(&self) -> crate::Result<FileLease> {
        let file = private_file(&self.database.with_file_name("initialize.lock"))?;
        let held = FileLease::exclusive_async(file).await;
        held.map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock => {
                "Another RoomKit Code instance is still opening this project; retry shortly".into()
            }
            _ => error.into(),
        })
    }
}

pub(crate) const SESSION_BUSY: &str = "This conversation is open in another RoomKit Code instance. Choose another session or close that instance";

pub(crate) struct SessionLeases {
    directory: File,
    // Sessions remain open across view changes, including their hooks and jobs.
    // None means shutdown finished: no stale handler may reclaim a session.
    leases: Mutex<Option<HashMap<String, FileLease>>>,
}

pub(crate) struct SessionClaim {
    id: String,
    lease: Option<FileLease>,
    _admission: FileLease,
}

impl SessionLeases {
    /// Claim before reading state that can cause a write. None means occupied.
    /// An uncommitted claim is released on errors or task cancellation.
    pub fn claim(&self, id: &str) -> io::Result<Option<SessionClaim>> {
        self.reserve(id, false)
    }

    pub(crate) fn claim_removal(&self, id: &str) -> io::Result<Option<SessionClaim>> {
        self.reserve(id, true)
    }

    fn reserve(&self, id: &str, removal: bool) -> io::Result<Option<SessionClaim>> {
        let admission = self.open_lock(
            &format!("admit-{}.lock", crate::digest::sha256_hex(id)),
            OFlags::RDWR | OFlags::CREATE,
        )?;
        let locked = if removal {
            FileExt::try_lock_exclusive(&admission)
        } else {
            FileExt::try_lock_shared(&admission)
        };
        if let Err(error) = locked {
            return if error.kind() == io::ErrorKind::WouldBlock {
                Ok(None)
            } else {
                Err(error)
            };
        }
        let admission = FileLease(admission);
        let leases = self
            .leases
            .lock()
            .map_err(|_| io::Error::other("Session ownership unavailable"))?;
        let leases = leases
            .as_ref()
            .ok_or_else(|| io::Error::other("Application is closed"))?;
        if leases.contains_key(id) {
            return Ok(Some(SessionClaim {
                id: id.into(),
                lease: None,
                _admission: admission,
            }));
        }
        let name = format!("{}.lock", crate::digest::sha256_hex(id));
        match FileLease::exclusive(self.open_lock(&name, OFlags::RDWR | OFlags::CREATE)?) {
            Ok(lease) => Ok(Some(SessionClaim {
                id: id.into(),
                lease: Some(lease),
                _admission: admission,
            })),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn removed(&self, claim: SessionClaim) {
        if let Some(held) = crate::sync::lock(&self.leases).as_mut() {
            held.remove(&claim.id);
        }
    }

    pub fn keep(&self, claim: SessionClaim) -> io::Result<()> {
        let mut leases = self
            .leases
            .lock()
            .map_err(|_| io::Error::other("Session ownership unavailable"))?;
        let leases = leases
            .as_mut()
            .ok_or_else(|| io::Error::other("Application is closed"))?;
        if let Some(lease) = claim.lease {
            leases.insert(claim.id, lease);
        }
        Ok(())
    }

    fn open_lock(&self, name: &str, flags: OFlags) -> io::Result<File> {
        directory::file_with_mode(
            &self.directory,
            name.as_ref(),
            flags,
            Mode::from_raw_mode(0o600),
        )
    }

    /// A live interactive receiver holds this for its lifetime. Older binaries and
    /// unattended launches can own a session without accepting correspondence.
    pub fn listen(&self, id: &str) -> io::Result<FileLease> {
        let name = format!("messages-{}.lock", crate::digest::sha256_hex(id));
        FileLease::exclusive_wait(self.open_lock(&name, OFlags::RDWR | OFlags::CREATE)?)
    }

    pub fn accepts_messages(&self, id: &str) -> io::Result<bool> {
        self.lock_held(&format!("messages-{}.lock", crate::digest::sha256_hex(id)))
    }

    fn lock_held(&self, name: &str) -> io::Result<bool> {
        let file = match self.open_lock(name, OFlags::RDONLY) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        match FileExt::try_lock_shared(&file) {
            Ok(()) => FileExt::unlock(&file).map(|()| false),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(true),
            Err(e) => Err(e),
        }
    }

    pub fn owns(&self, id: &str) -> bool {
        crate::sync::lock(&self.leases)
            .as_ref()
            .is_some_and(|held| held.contains_key(id))
    }

    pub fn busy(&self, id: &str) -> io::Result<bool> {
        let held = crate::sync::lock(&self.leases);
        let leases = held
            .as_ref()
            .ok_or_else(|| io::Error::other("Application is closed"))?;
        if self.lock_held(&format!("admit-{}.lock", crate::digest::sha256_hex(id)))? {
            return Ok(true);
        }
        if leases.contains_key(id) {
            return Ok(false);
        }
        self.lock_held(&format!("{}.lock", crate::digest::sha256_hex(id)))
    }

    pub fn close(&self) {
        crate::sync::lock(&self.leases).take();
    }
}

/// Replaces the file at `path` with `bytes`, whole or not at all: written
/// to a private temporary file beside it, flushed, renamed over it, then
/// its directory flushed, without which a crash can undo the rename. The
/// one way a state file is written.
///
/// Once renamed, the file is replaced: a directory that refuses to be
/// flushed (some network and FUSE file systems do) makes the rename less
/// durable, not undone, so it is no failure of the write. Reporting one
/// would have callers keep a revision the file no longer has.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Both fsyncs can wait on the volume. Let other runtime tasks run even
    // when a synchronous profile transaction owns the documents being saved.
    crate::sync::blocking(|| persist_atomic(path, bytes))
}

fn persist_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("A state file has a directory"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    let _ = File::open(directory).and_then(|directory| directory.sync_all());
    Ok(())
}

/// Inspect the directory itself before operating on any of its children.
pub(crate) fn directory_exists(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other("Expected a directory, not a link or file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Open a bounded regular input without following a final symlink or waiting on a FIFO.
pub(crate) fn read_regular(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    read_limited(open_regular(path, OpenOptions::new().read(true))?, limit)
}

/// Apply the file type check to the descriptor that the caller will use.
pub(crate) fn open_regular(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    options
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular file",
        ));
    }
    Ok(file)
}

pub(crate) fn read_limited(file: File, limit: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular file within its size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File grew beyond its size limit",
        ));
    }
    Ok(bytes)
}

pub(crate) fn private_file(path: &Path) -> std::io::Result<File> {
    open_regular(
        path,
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn linked_private_directories_leave_the_target_untouched() -> Result<()> {
        use std::os::unix::fs::symlink;
        let state = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let alias = state.path().join("alias");
        symlink(outside.path(), &alias)?;
        assert!(Storage::open(&alias.join("."), Path::new("project")).is_err());
        let path = project_directory(state.path(), Path::new("project"));
        std::fs::create_dir(state.path().join("projects"))?;
        std::fs::set_permissions(outside.path(), std::fs::Permissions::from_mode(0o755))?;
        symlink(outside.path(), &path)?;
        assert!(Storage::open(state.path(), Path::new("project")).is_err());
        std::fs::remove_file(&path)?;
        std::fs::create_dir(&path)?;
        symlink(outside.path(), path.join("session-locks"))?;
        assert!(Storage::open(state.path(), Path::new("project")).is_err());
        assert_eq!(
            outside.path().metadata()?.permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(std::fs::read_dir(outside.path())?.count(), 0);
        Ok(())
    }

    fn removal_claim(leases: &SessionLeases) -> Result<()> {
        let removal = leases.claim_removal("one")?.ok_or("removal unavailable")?;
        assert!(leases.busy("one")?);
        assert!(leases.claim("one")?.is_none());
        assert!(leases.claim_removal("one")?.is_none());
        drop(removal);
        Ok(())
    }

    #[test]
    fn successful_removal_releases_the_retained_session() -> Result<()> {
        let state = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let first = Storage::open(state.path(), root.path())?.sessions;
        let second = Storage::open(state.path(), root.path())?.sessions;
        first.keep(first.claim("saved")?.ok_or("busy")?)?;
        let removal = first.claim_removal("saved")?.ok_or("busy")?;
        assert!(second.claim("saved")?.is_none());
        first.removed(removal);
        assert!(second.claim("saved")?.is_some());
        Ok(())
    }

    #[test]
    fn persistence_is_private_and_lock_releases_with_owner() -> Result<()> {
        let root = tempfile::tempdir()?;
        let state = tempfile::tempdir()?;
        let storage = Storage::open(state.path(), root.path())?;
        assert_eq!(
            std::fs::metadata(&storage.database)?.permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(storage.database.parent().ok_or("Missing parent")?)?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // Directories created loosely by another tool are made private again.
        let locks = storage.database.with_file_name("session-locks");
        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o755))?;
        let second = Storage::open(state.path(), root.path())?;
        assert_eq!(
            std::fs::metadata(&locks)?.permissions().mode() & 0o777,
            0o700
        );
        assert!(!second.sessions.busy("absent")?);
        assert!(!second.sessions.accepts_messages("absent")?);
        assert_eq!(std::fs::read_dir(&locks)?.count(), 0);
        let listening = storage.sessions.listen("one")?;
        assert!(second.sessions.accepts_messages("one")?);
        drop(listening);
        assert!(!second.sessions.accepts_messages("one")?);
        let claim = storage.sessions.claim("one")?.ok_or("Missing claim")?;
        storage.sessions.keep(claim)?;
        removal_claim(&storage.sessions)?;
        assert!(!storage.sessions.busy("one")?);
        assert!(second.sessions.busy("one")?);
        assert!(second.sessions.claim("one")?.is_none());
        assert!(second.sessions.claim("two")?.is_some());
        // Model the shared open-file-description inherited during process spawn.
        let transient_duplicate = storage
            .sessions
            .leases
            .lock()
            .map_err(|_| "poisoned")?
            .as_ref()
            .ok_or("closed")?
            .get("one")
            .ok_or("missing")?
            .0
            .try_clone()?;
        storage.sessions.close();
        assert!(second.sessions.claim("one")?.is_some());
        drop(transient_duplicate);
        Ok(())
    }
}
