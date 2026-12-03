//! Versioned private JSON documents. No values are copied into conversation storage.

use crate::storage::FileLease;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) struct Document<T> {
    pub value: T,
    path: PathBuf,
    revision: Option<Vec<u8>>,
}

/// The name a settings file is told by in an error: its file name, which
/// says which of the profile files it is, never its directory.
fn named(path: &Path) -> String {
    path.file_name().map_or_else(
        || "settings".into(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let name = named(path);
    let file = match crate::storage::open_regular(path, OpenOptions::new().read(true)) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(format!("Cannot read the local settings file {name}")),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file
            .metadata()
            .map_err(|_| format!("Cannot inspect {name}"))?
            .permissions()
            .mode()
            & 0o077
            != 0
        {
            return Err(format!(
                "The settings file {name} must be private (chmod 600)"
            ));
        }
    }
    crate::storage::read_limited(file, 2_097_152)
        .map(Some)
        .map_err(|_| format!("Cannot read the local settings file {name} within its 2 MiB limit"))
}

impl<T: Serialize + DeserializeOwned + Default> Document<T> {
    pub fn revision(&self) -> Option<Vec<u8>> {
        self.revision.clone()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file still holds what was loaded, for a change that depends
    /// on it and writes other files first.
    pub fn is_current(&self) -> Result<bool, String> {
        Ok(read(&self.path)?.map(|b| Sha256::digest(b).to_vec()) == self.revision)
    }
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let bytes = read(&path)?;
        let value = bytes
            .as_ref()
            .map(|bytes| {
                serde_json::from_slice(bytes).map_err(|_| {
                    format!(
                        "Invalid local settings file {}; its contents were not printed",
                        named(&path)
                    )
                })
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            value,
            path,
            revision: bytes.map(|b| Sha256::digest(b).to_vec()),
        })
    }

    pub fn reload(&mut self) -> Result<(), String> {
        *self = Self::load(self.path.clone())?;
        Ok(())
    }

    fn encoded(value: &T) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec_pretty(value).map_err(|_| "Cannot encode settings")?;
        if bytes.len() > 2_097_152 {
            return Err("Settings storage exceeds 2 MiB".into());
        }
        Ok(bytes)
    }

    fn lock_current(&self) -> Result<(FileLease, Option<Vec<u8>>), String> {
        let lock = crate::storage::private_file(&self.path.with_extension("lock"))
            .map_err(|_| "Cannot open settings lock")?;
        let lease = FileLease::exclusive(lock)
            .map_err(|_| "Settings are being edited elsewhere; retry shortly")?;
        let previous = read(&self.path)?;
        if previous.as_ref().map(|b| Sha256::digest(b).to_vec()) != self.revision {
            return Err("Settings changed in another instance; cancel and reopen the form".into());
        }
        Ok((lease, previous))
    }

    fn commit(&mut self, value: T, bytes: &[u8]) {
        self.revision = Some(Sha256::digest(bytes).to_vec());
        self.value = value;
    }

    /// Optimistic revision check under a short cross-process lock.
    pub fn save(&mut self, value: T) -> Result<(), String> {
        crate::sync::blocking(|| {
            let bytes = Self::encoded(&value)?;
            let (_lease, _) = self.lock_current()?;
            crate::storage::write_atomic(&self.path, &bytes)
                .map_err(|_| "Cannot replace settings atomically")?;
            self.commit(value, &bytes);
            Ok(())
        })
    }

    fn prepare(&self, value: &T) -> Result<Replacement, String> {
        let bytes = Self::encoded(value)?;
        let (lease, previous) = self.lock_current()?;
        let mut change = Replacement {
            path: self.path.clone(),
            revision: Sha256::digest(&bytes).to_vec(),
            next: None,
            previous: None,
            published: false,
            _lease: lease,
        };
        if previous.as_deref() != Some(&bytes) {
            change.next = Some(change.stage(&bytes, ".settings-next-")?);
            let backup = format!(".{}.previous-", named(&self.path));
            change.previous = previous
                .as_deref()
                .map(|old| change.stage(old, &backup))
                .transpose()?;
        }
        Ok(change)
    }

    fn apply(&mut self, value: T, change: Replacement, complete: bool) {
        if complete || change.published {
            self.revision = Some(change.revision);
            self.value = value;
        }
    }

    /// All participants are locked and staged before the first rename. Callers
    /// order them so that a process exit between renames cannot grant privileges.
    pub fn save_pair<U: Serialize + DeserializeOwned + Default>(
        &mut self,
        value: T,
        other: &mut Document<U>,
        other_value: U,
    ) -> Result<(), String> {
        crate::sync::blocking(|| {
            let mut changes = [self.prepare(&value)?, other.prepare(&other_value)?];
            let result = publish(&mut changes);
            let [first, second] = changes;
            self.apply(value, first, result.is_ok());
            other.apply(other_value, second, result.is_ok());
            result
        })
    }

    pub fn save_many(documents: Vec<(&mut Self, T)>) -> Result<(), String> {
        crate::sync::blocking(|| {
            let mut changes = documents
                .iter()
                .map(|(doc, value)| doc.prepare(value))
                .collect::<Result<Vec<_>, _>>()?;
            let result = publish(&mut changes);
            for ((doc, value), change) in documents.into_iter().zip(changes) {
                doc.apply(value, change, result.is_ok());
            }
            result
        })
    }
}

/// Both replacements are staged beside the destination. Recovery from a failed
/// rename needs no additional disk space and holds the original document lock.
struct Replacement {
    path: PathBuf,
    revision: Vec<u8>,
    next: Option<NamedTempFile>,
    previous: Option<NamedTempFile>,
    published: bool,
    _lease: FileLease,
}

impl Replacement {
    fn stage(&self, bytes: &[u8], prefix: &str) -> Result<NamedTempFile, String> {
        let directory = self.path.parent().ok_or("Missing settings directory")?;
        let create = || -> io::Result<_> {
            let mut file = tempfile::Builder::new()
                .prefix(prefix)
                .tempfile_in(directory)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            Ok(file)
        };
        create().map_err(|_| format!("Cannot stage settings file {}", named(&self.path)))
    }

    fn flush_directory(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = File::open(parent).and_then(|directory| directory.sync_all());
        }
    }

    fn publish(&mut self) -> io::Result<()> {
        if let Some(file) = self.next.take() {
            file.persist(&self.path)?;
            self.published = true;
            self.flush_directory();
        }
        Ok(())
    }

    fn restore(&mut self) -> io::Result<()> {
        if self.published {
            match self.previous.take() {
                Some(previous) => {
                    if let Err(failed) = previous.persist(&self.path) {
                        self.previous = Some(failed.file);
                        return Err(failed.error);
                    }
                }
                None => std::fs::remove_file(&self.path)?,
            }
            self.published = false;
            self.flush_directory();
        }
        Ok(())
    }
}

fn publish(changes: &mut [Replacement]) -> Result<(), String> {
    for index in 0..changes.len() {
        if changes[index].publish().is_err() {
            let failed = named(&changes[index].path);
            rollback(&mut changes[..index], &failed)?;
            return Err(format!("Cannot replace settings file {failed} atomically"));
        }
    }
    Ok(())
}

fn rollback(changes: &mut [Replacement], failed: &str) -> Result<(), String> {
    for change in changes.iter_mut().rev() {
        // Earlier restrictions must stay in place if the definition they
        // protect could not itself be rolled back.
        if change.restore().is_err() {
            let failed_restore = named(&change.path);
            for remaining in changes.iter_mut().filter(|change| change.published) {
                if let Some(previous) = remaining.previous.as_mut() {
                    previous.disable_cleanup(true);
                }
            }
            return Err(format!(
                "Could not save {failed} or restore {failed_restore}. Original files are kept beside affected settings as .<name>.previous-*. Repair the files before retrying."
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "A fixture filesystem failure should fail the test"
    )]
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn concurrent_project_edit_cannot_overwrite_a_newer_shared_connection() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("connections.json");
        let mut first = Document::<Value>::load(path.clone()).unwrap();
        let mut second = Document::<Value>::load(path.clone()).unwrap();
        first.save(json!({"first": true})).unwrap();
        assert!(second.save(json!({"second": true})).is_err());
        assert_eq!(
            Document::<Value>::load(path).unwrap().value,
            json!({"first": true})
        );
        second.reload().unwrap();
        second.save(json!({"second": true})).unwrap();
    }

    #[test]
    fn a_paired_save_validates_and_locks_both_files_before_publishing() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("agents.json");
        let second = temp.path().join("project.json");
        let mut agents = Document::<Value>::load(first.clone()).unwrap();
        let mut project = Document::<Value>::load(second.clone()).unwrap();
        let mut rival = Document::<Value>::load(second.clone()).unwrap();
        rival.save(json!({"disabled": true})).unwrap();
        assert!(agents.save_pair(json!(1), &mut project, json!(2)).is_err());
        assert!(!first.exists());
        project.reload().unwrap();
        let lock = crate::storage::private_file(&second.with_extension("lock")).unwrap();
        let _held = FileLease::exclusive(lock).unwrap();
        assert!(agents.save_pair(json!(1), &mut project, json!(2)).is_err());
        assert!(!first.exists());
        assert_eq!(project.value, json!({"disabled": true}));
    }

    #[test]
    fn a_late_rename_failure_restores_changed_and_new_documents() {
        let temp = tempfile::tempdir().unwrap();
        let mut old = Document::<Value>::load(temp.path().join("old.json")).unwrap();
        let new = Document::<Value>::load(temp.path().join("new.json")).unwrap();
        let last = Document::<Value>::load(temp.path().join("last.json")).unwrap();
        old.save(json!({"skills": ["private-review"]})).unwrap();
        let original = std::fs::read(old.path()).unwrap();
        let mut changes = [
            old.prepare(&json!({})).unwrap(),
            new.prepare(&json!(1)).unwrap(),
            last.prepare(&json!(2)).unwrap(),
        ];
        // The final write has already passed validation, staging and locking.
        // A directory at its destination makes only its rename fail.
        std::fs::create_dir(last.path()).unwrap();
        assert!(publish(&mut changes).is_err());
        assert_eq!(std::fs::read(old.path()).unwrap(), original);
        assert!(!new.path().exists());
        assert!(old.is_current().unwrap());
    }

    #[test]
    fn an_unrestorable_definition_keeps_prior_restrictions_and_their_original_files() {
        let temp = tempfile::tempdir().unwrap();
        let mut choices = Document::<Value>::load(temp.path().join("project.json")).unwrap();
        let mut global = Document::<Value>::load(temp.path().join("agents.json")).unwrap();
        choices.save(json!({"allowed": ["old"]})).unwrap();
        global.save(json!({})).unwrap();
        let mut changes = [
            choices.prepare(&json!({})).unwrap(),
            global.prepare(&json!({"new": true})).unwrap(),
        ];
        for change in &mut changes {
            change.publish().unwrap();
        }
        // A concurrent filesystem change prevents restoring the global definition.
        std::fs::remove_file(global.path()).unwrap();
        std::fs::create_dir(global.path()).unwrap();
        let saved = changes[0].previous.as_ref().unwrap().path().to_owned();
        assert!(rollback(&mut changes, "current.json").is_err());
        drop(changes);
        assert_eq!(
            Document::<Value>::load(choices.path().to_owned())
                .unwrap()
                .value,
            json!({})
        );
        assert_eq!(
            Document::<Value>::load(saved).unwrap().value,
            json!({"allowed": ["old"]})
        );
    }

    #[cfg(unix)]
    #[test]
    fn credential_files_are_private_and_symlinks_are_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("connections.json");
        let mut doc = Document::<Value>::load(path.clone()).unwrap();
        doc.save(json!({"secret": "fixture-secret"})).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let link = temp.path().join("link.json");
        symlink(&path, &link).unwrap();
        assert!(Document::<Value>::load(link).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Document::<Value>::load(path).is_err());
    }
}
