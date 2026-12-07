use super::{FileAccess, Settings};
use crate::storage::{FileLease, directory, document::Document};
use rustix::fs::{AtFlags, Dir, FileType, Mode, statat, unlinkat};
use std::{ffi::OsStr, fs::File, io, os::unix::fs::MetadataExt, path::PathBuf};

pub(super) struct Scratchpad<'a> {
    access: &'a FileAccess,
    temporary: bool,
    name: String,
}

impl Scratchpad<'_> {
    pub(super) fn path(&self, canonical: bool) -> PathBuf {
        let parent = if !self.temporary {
            self.access.state.join("scratchpads")
        } else if canonical {
            self.access.temp_parent.join("roomkit-code")
        } else {
            self.access.temp_display.clone()
        };
        parent.join(&self.name)
    }

    fn container(&self, create: bool) -> io::Result<File> {
        let (base, name) = if self.temporary {
            (&self.access.temp_parent, "roomkit-code")
        } else {
            (&self.access.state, "scratchpads")
        };
        let dir = directory::child(&directory::open(base)?, OsStr::new(name), mode(create))?;
        if self.temporary {
            let metadata = dir.metadata()?;
            if metadata.uid() != rustix::process::geteuid().as_raw() || metadata.mode() & 0o077 != 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "{} must be a private directory owned by the current user (mode 0700)",
                        self.access.temp_display.display()
                    ),
                ));
            }
        }
        Ok(dir)
    }

    pub(super) fn open(&self, create: bool) -> io::Result<File> {
        directory::child(
            &self.container(create)?,
            OsStr::new(&self.name),
            mode(create),
        )
    }

    /// Retire an unused legacy directory only if the kernel confirms it is empty.
    /// An active tool or any entry (including a dotfile) keeps it in place.
    fn retire_if_empty(&self, replacement: &Scratchpad<'_>) -> io::Result<bool> {
        let Some(parent) = existing(self.container(false))? else {
            return Ok(true);
        };
        let Some(dir) = existing(directory::child(&parent, OsStr::new(&self.name), None))? else {
            return Ok(true);
        };
        for entry in Dir::read_from(&dir)? {
            if !matches!(entry?.file_name().to_bytes(), b"." | b"..") {
                return Ok(false);
            }
        }
        let _lease = match FileLease::exclusive(dir) {
            Ok(lease) => lease,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        };
        replacement.open_current()?;
        match unlinkat(&parent, self.name.as_str(), AtFlags::REMOVEDIR) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(true),
            Err(rustix::io::Errno::NOTEMPTY | rustix::io::Errno::EXIST) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Only temporary scratchpads are recreated (the system can purge /tmp).
    /// A stale reader must never recreate a legacy path retired by another instance.
    pub(super) fn open_current(&self) -> io::Result<File> {
        self.open(self.temporary)
    }

    pub(super) fn remove(&self) -> Result<(), String> {
        let remove = || -> io::Result<()> {
            let Some(parent) = existing(self.container(false))? else {
                return Ok(());
            };
            let Some(dir) = existing(directory::child(&parent, OsStr::new(&self.name), None))?
            else {
                return Ok(());
            };
            let _lease = crate::storage::FileLease::exclusive(dir.try_clone()?)?;
            clear(&dir)?;
            Ok(unlinkat(&parent, self.name.as_str(), AtFlags::REMOVEDIR)?)
        };
        remove().map_err(|e| format!("Cannot remove the conversation scratchpad: {e}"))
    }
}

fn mode(create: bool) -> Option<Mode> {
    create.then(|| Mode::from_raw_mode(0o700))
}

impl FileAccess {
    pub(super) fn scratch(&self, room: &str, temporary: bool) -> Scratchpad<'_> {
        // Room names can repeat in two projects or two independent state directories.
        let name = if temporary {
            crate::digest::sha256_hex(
                [
                    self.state.as_os_str().as_encoded_bytes(),
                    b"\0",
                    room.as_bytes(),
                ]
                .concat(),
            )
        } else {
            crate::digest::sha256_hex(room)
        };
        Scratchpad {
            access: self,
            temporary,
            name,
        }
    }

    pub(super) fn enable(&self, room: &str, enabled: bool) -> Result<(), String> {
        self.configure_scratch(&mut self.settings()?, room, enabled)
    }

    fn configure_scratch(
        &self,
        doc: &mut Document<Settings>,
        room: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let mut next = doc.value.clone();
        let current = next.rooms.entry(room.into()).or_default();
        let original = (current.scratch, current.temporary_scratch);
        if enabled {
            current.temporary_scratch = current.temporary_scratch
                || self
                    .scratch(room, false)
                    .retire_if_empty(&self.scratch(room, true))
                    .map_err(|e| format!("Cannot check the previous scratchpad: {e}"))?;
            self.scratch(room, current.temporary_scratch)
                .open_current()
                .map_err(|e| format!("Cannot open the conversation scratchpad: {e}"))?;
        }
        current.scratch = enabled;
        let desired = (current.scratch, current.temporary_scratch);
        if desired != original
            && let Err(error) = doc.save(next)
        {
            // Two first accesses can both select the same temporary directory.
            doc.reload()?;
            if !doc
                .value
                .rooms
                .get(room)
                .is_some_and(|r| (r.scratch, r.temporary_scratch) == desired)
            {
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn scratch_settings(&self, room: &str) -> Result<Document<Settings>, String> {
        let mut doc = self.settings()?;
        if doc
            .value
            .rooms
            .get(room)
            .is_some_and(|r| r.scratch && !r.temporary_scratch && !r.project_only)
        {
            self.configure_scratch(&mut doc, room, true)?;
        }
        Ok(doc)
    }

    fn enabled_scratch(&self, room: &str) -> Result<Scratchpad<'_>, String> {
        let doc = self.scratch_settings(room)?;
        let current = doc
            .value
            .rooms
            .get(room)
            .filter(|r| r.scratch && !r.project_only)
            .ok_or("Enable scratchpad access for this conversation first.")?;
        Ok(self.scratch(room, current.temporary_scratch))
    }

    pub(super) fn open_scratch(&self, room: &str) -> Result<(), String> {
        let scratch = self.enabled_scratch(room)?;
        scratch
            .open_current()
            .map_err(|e| format!("Cannot open the scratchpad: {e}"))?;
        let path = scratch.path(false);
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
        let dir = self
            .enabled_scratch(room)?
            .open_current()
            .map_err(|e| e.to_string())?;
        let _lease = dir
            .try_clone()
            .and_then(crate::storage::FileLease::exclusive)
            .map_err(|e| format!("Cannot empty a scratchpad in use: {e}"))?;
        clear(&dir).map_err(|e| format!("Cannot empty the scratchpad: {e}"))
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
