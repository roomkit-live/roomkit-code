//! Immutable versions and atomic activation, confined to an explicitly managed install.
use super::*;
use crate::storage::{self, FileLease};
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// How the command names a version, and what the system needs around it.
#[cfg(unix)]
#[path = "install/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "install/windows.rs"]
mod platform;

pub use platform::COMMAND;

/// What the installation keeps, beside the command.
const ROOT: &str = ".roomkit-code";

#[derive(Clone, Debug)]
pub struct Installation {
    pub bin: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    version: String,
    target: String,
    sha256: String,
}

pub fn digest(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > MAX_BINARY {
        return Err("Invalid release binary size or type".into());
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut size = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > MAX_BINARY {
            return Err("Release binary exceeds size limit".into());
        }
        hash.update(&buf[..n]);
    }
    Ok(crate::digest::hex(&hash.finalize()))
}

fn regular_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(()),
        Ok(_) => Err("Managed installation directory must not be a symlink".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

impl Installation {
    pub fn root(&self) -> PathBuf {
        self.bin.join(ROOT)
    }
    fn versions(&self) -> PathBuf {
        self.root().join("versions")
    }
    /// The installation `exe` was started from, and the file of its version,
    /// which no update rewrites.
    pub fn detect(exe: &Path) -> Option<(Self, PathBuf)> {
        let (bin, version) = platform::installed(exe)?;
        let installation = Self { bin };
        let dir = installation.version_named(&version).ok()?;
        Some((installation, dir.join(COMMAND)))
    }
    fn lock(&self) -> Result<FileLease> {
        regular_dir(&self.root())?;
        regular_dir(&self.versions())?;
        // Do not truncate or follow a link supplied as a lock file.
        let file = storage::open_regular(
            &self.root().join("install.lock"),
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false),
        )?;
        // Explicit unlock also releases transient copies inherited by a child
        // between fork and exec, just like the application's storage lease.
        FileLease::exclusive(file).map_err(|_| "Another installation or update is running".into())
    }
    fn version_at(&self, dir: &Path) -> Result<Receipt> {
        if fs::symlink_metadata(dir)?.file_type().is_symlink()
            || dir.parent() != Some(self.versions().as_path())
        {
            return Err("Invalid managed version directory".into());
        }
        let receipt = dir.join("release.json");
        if fs::symlink_metadata(&receipt)?.file_type().is_symlink()
            || fs::metadata(&receipt)?.len() > 4096
        {
            return Err("Invalid installation receipt".into());
        }
        let r: Receipt = serde_json::from_slice(&fs::read(receipt)?)?;
        version(&r.version)?;
        if r.target != TARGET
            || r.sha256.len() != 64
            || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Installation receipt has an invalid target or checksum".into());
        }
        let exe = dir.join(COMMAND);
        if fs::symlink_metadata(&exe)?.file_type().is_symlink() || digest(&exe)? != r.sha256 {
            return Err("Installed binary checksum does not match its receipt".into());
        }
        Ok(r)
    }
    /// The directory of the version `name`, checked against its receipt.
    fn version_named(&self, name: &OsStr) -> Result<PathBuf> {
        let dir = self.versions().join(name);
        self.version_at(&dir)?;
        Ok(dir)
    }
    fn current(&self) -> Result<OsString> {
        let name = platform::current(&self.bin)?;
        self.version_named(&name)?;
        Ok(name)
    }
    pub fn previous(&self) -> Result<String> {
        let name = platform::previous(&self.bin)
            .and_then(|name| self.version_named(&name).map(|_| name))
            .map_err(|_| "No verified previous version is available for rollback")?;
        if self.current()? == name {
            return Err("No different previous version is available".into());
        }
        Ok(self.version_at(&self.versions().join(name))?.version)
    }
    pub fn ensure_current(&self, exe: &Path) -> Result<()> {
        const RESTART: &str =
            "Another version was activated. Restart RoomKit Code before updating again";
        // A later update may have removed this process's version directory.
        let running = exe.canonicalize().map_err(|_| RESTART)?;
        // The configured bin directory can contain an alias such as macOS's
        // /var -> /private/var. Resolve both sides after validating the receipt.
        let current = self.versions().join(self.current()?).join(COMMAND);
        if current.canonicalize()? != running {
            return Err(RESTART.into());
        }
        Ok(())
    }
    pub fn activate(
        &self,
        source: &Path,
        release: &str,
        checksum: &str,
        expected_exe: Option<&Path>,
    ) -> Result<()> {
        version(release)?;
        fs::create_dir_all(&self.bin)?;
        let _lock = self.lock()?;
        let exists = fs::symlink_metadata(self.bin.join(COMMAND)).is_ok();
        if exists && !platform::managed(&self.bin) {
            return Err(
                "roomkit-code already exists here and is not managed; choose another --install-dir"
                    .into(),
            );
        }
        if let Some(exe) = expected_exe {
            self.ensure_current(exe)?;
        }
        let old = if exists { Some(self.current()?) } else { None };
        if digest(source)? != checksum {
            return Err("Downloaded binary checksum mismatch; installation unchanged".into());
        }
        let name = OsString::from(format!("{release}-{checksum}"));
        let dir = self.versions().join(&name);
        if !dir.exists() {
            let staging = tempfile::Builder::new()
                .prefix(".stage-")
                .tempdir_in(self.versions())?;
            let binary = staging.path().join(COMMAND);
            fs::copy(source, &binary)?;
            platform::executable(&binary)?;
            if digest(&binary)? != checksum {
                return Err("Staged binary checksum mismatch".into());
            }
            fs::File::options().write(true).open(&binary)?.sync_all()?;
            let mut meta = fs::File::create(staging.path().join("release.json"))?;
            meta.write_all(&serde_json::to_vec(&Receipt {
                version: release.into(),
                target: TARGET.into(),
                sha256: checksum.into(),
            })?)?;
            meta.sync_all()?;
            // Windows renames no directory that has an open file.
            drop(meta);
            platform::executable(staging.path())?;
            platform::sync(staging.path())?;
            fs::rename(staging.path(), &dir)?;
            let _ = staging.keep();
            platform::sync(&self.versions())?;
        }
        self.version_at(&dir)?;
        if old.as_ref() != Some(&name) {
            if let Some(old) = old {
                platform::set_previous(&self.bin, &old)?;
            }
            // Activation is last. Before it, crashes leave the old current version intact.
            platform::set_current(&self.bin, &name)?;
        }
        self.prune();
        Ok(())
    }

    /// Remove every version but the current and previous ones, and staging
    /// left by an interrupted installation: each update adds up to
    /// `MAX_BINARY`. Runs under the installation lock, once the command names
    /// its new version. A running process keeps its binary; a version that
    /// cannot be removed now is removed by a later update.
    fn prune(&self) {
        let Ok(current) = platform::current(&self.bin) else {
            return;
        };
        let previous = platform::previous(&self.bin).ok();
        let Ok(entries) = fs::read_dir(self.versions()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !directory || name == current || Some(&name) == previous.as_ref() {
                continue;
            }
            // Windows does not remove the binary of a running process: what
            // is left must not pass for the version.
            let removed = self
                .versions()
                .join(format!(".removed-{}", uuid::Uuid::new_v4()));
            if fs::rename(entry.path(), &removed).is_ok() {
                let _ = fs::remove_dir_all(removed);
            }
        }
    }
    pub fn rollback(&self, exe: &Path, expected: &str) -> Result<()> {
        let _lock = self.lock()?;
        self.ensure_current(exe)?;
        let old = self.current()?;
        let previous = platform::previous(&self.bin)?;
        if previous == old || self.version_at(&self.versions().join(&previous))?.version != expected
        {
            return Err("The previous version changed; review rollback again".into());
        }
        // The version asked for is activated first: stopped between the two,
        // the rollback happened. The other order would leave both names on
        // the version being left, and the one asked for to be pruned.
        platform::set_current(&self.bin, &previous)?;
        platform::set_previous(&self.bin, &old)
    }
}
