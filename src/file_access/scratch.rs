use super::FileAccess;
use crate::storage::directory;
use rustix::fs::{AtFlags, Dir, FileType, Mode, statat, unlinkat};
use std::{ffi::OsStr, fs::File, io};

fn container(access: &FileAccess, create: bool) -> io::Result<File> {
    directory::child(
        &directory::open(&access.state)?,
        OsStr::new("scratchpads"),
        create.then(|| Mode::from_raw_mode(0o700)),
    )
}

impl FileAccess {
    pub(super) fn enable(&self, room: &str, enabled: bool) -> Result<(), String> {
        let mut doc = self.settings()?;
        if enabled {
            let open = || -> io::Result<File> {
                directory::child(
                    &container(self, true)?,
                    OsStr::new(&crate::digest::sha256_hex(room)),
                    Some(Mode::from_raw_mode(0o700)),
                )
            };
            open().map_err(|e| format!("Cannot open the conversation scratchpad: {e}"))?;
        }
        let mut next = doc.value.clone();
        next.rooms.entry(room.into()).or_default().scratch = enabled;
        doc.save(next)
    }

    pub(super) fn open_scratch(&self, room: &str) -> Result<(), String> {
        let path = self.scratch(room);
        directory::open(&path).map_err(|e| format!("Cannot open the scratchpad: {e}"))?;
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let mut child = std::process::Command::new(opener)
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot open the file manager: {e}"))?;
        // Some desktop openers wait for the window to close. Reap them without
        // holding the settings page open; report immediate launch failures.
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(child.wait());
        });
        match result.recv_timeout(std::time::Duration::from_millis(300)) {
            Ok(Ok(status)) if status.success() => Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(()),
            _ => Err(format!(
                "Cannot open the file manager. The scratchpad is at {}.",
                path.display()
            )),
        }
    }

    pub(super) fn empty(&self, room: &str) -> Result<(), String> {
        let dir = directory::open(&self.scratch(room)).map_err(|e| e.to_string())?;
        let _lease = dir
            .try_clone()
            .and_then(crate::storage::FileLease::exclusive)
            .map_err(|e| format!("Cannot empty a scratchpad in use: {e}"))?;
        clear(&dir).map_err(|e| format!("Cannot empty the scratchpad: {e}"))
    }

    pub(super) fn remove_scratch(&self, room: &str) -> Result<(), String> {
        let remove = || -> io::Result<()> {
            let Some(parent) = existing(container(self, false))? else {
                return Ok(());
            };
            let name = crate::digest::sha256_hex(room);
            let Some(dir) = existing(directory::child(&parent, OsStr::new(&name), None))? else {
                return Ok(());
            };
            let _lease = crate::storage::FileLease::exclusive(dir.try_clone()?)?;
            clear(&dir)?;
            Ok(unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR)?)
        };
        remove().map_err(|e| format!("Cannot remove the conversation scratchpad: {e}"))
    }
}

fn existing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

// Pin each directory while unlinking its children. A symlink in a scratchpad
// is just an entry to unlink, even if it points at another conversation.
fn clear(dir: &File) -> io::Result<()> {
    let mut names = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
            names.push(entry.file_name().to_owned());
        }
    }
    for name in names {
        let kind = FileType::from_raw_mode(statat(dir, &name, AtFlags::SYMLINK_NOFOLLOW)?.st_mode);
        if kind == FileType::Directory {
            use std::os::unix::ffi::OsStrExt;
            clear(&directory::child(
                dir,
                OsStr::from_bytes(name.to_bytes()),
                None,
            )?)?;
            unlinkat(dir, &name, AtFlags::REMOVEDIR)?;
        } else {
            unlinkat(dir, &name, AtFlags::empty())?;
        }
    }
    Ok(())
}
