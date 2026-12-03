//! Versioned private JSON documents. No values are copied into conversation storage.

use crate::storage::FileLease;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    path::{Path, PathBuf},
};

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

    pub fn check_size(value: &T) -> Result<(), String> {
        Self::encoded(value).map(drop)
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
        let bytes = Self::encoded(&value)?;
        let (_lease, _) = self.lock_current()?;
        crate::storage::write_atomic(&self.path, &bytes)
            .map_err(|_| "Cannot replace settings atomically")?;
        self.commit(value, &bytes);
        Ok(())
    }

    /// Validate and lock both documents before publishing the first. Callers
    /// choose a recoverable order in case the process exits between renames.
    pub fn save_pair<U: Serialize + DeserializeOwned + Default>(
        &mut self,
        value: T,
        other: &mut Document<U>,
        other_value: U,
    ) -> Result<(), String> {
        let bytes = Self::encoded(&value)?;
        let next = Document::encoded(&other_value)?;
        let (_first_lock, before) = self.lock_current()?;
        let (_second_lock, second_before) = other.lock_current()?;
        let changed = before.as_deref() != Some(bytes.as_slice());
        if changed {
            crate::storage::write_atomic(&self.path, &bytes)
                .map_err(|_| "Cannot replace settings atomically")?;
        }
        if second_before.as_deref() != Some(next.as_slice())
            && crate::storage::write_atomic(&other.path, &next).is_err()
        {
            if changed {
                let restored = match before {
                    Some(before) => crate::storage::write_atomic(&self.path, &before),
                    None => std::fs::remove_file(&self.path),
                };
                if restored.is_err() {
                    self.commit(value, &bytes);
                    return Err(format!(
                        "Saved {} but could not save {}; retry the change",
                        named(&self.path),
                        named(&other.path)
                    ));
                }
            }
            return Err("Cannot replace settings atomically".into());
        }
        self.commit(value, &bytes);
        other.commit(other_value, &next);
        Ok(())
    }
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
