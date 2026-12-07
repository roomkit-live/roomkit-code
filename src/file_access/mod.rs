//! Native file-tool access. The host selects grants; the engine supplies the room.
mod panel;
mod scratch;
#[cfg(test)]
mod tests;
mod tools;

use crate::storage::{FileLease, directory, document::Document};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize)]
struct Grant {
    path: PathBuf,
    given: PathBuf,
    write: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Room {
    folders: BTreeMap<String, Grant>,
    scratch: bool,
    #[serde(default)]
    project_only: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Settings {
    project: BTreeMap<String, Grant>,
    rooms: BTreeMap<String, Room>,
}

pub(crate) struct Scope {
    pub roots: Vec<(PathBuf, PathBuf)>,
    pub excluded: Vec<PathBuf>,
}

pub(crate) struct FileAccess {
    root: PathBuf,
    state: PathBuf,
    private: PathBuf,
    forms: Mutex<BTreeMap<String, String>>,
}

impl FileAccess {
    pub fn new(root: &Path, state: &Path, private: &Path) -> std::io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
            state: state.canonicalize()?,
            private: private.canonicalize()?,
            forms: Mutex::default(),
        })
    }

    fn settings(&self) -> Result<Document<Settings>, String> {
        Document::load(self.state.join("file-access.json"))
    }

    fn scratch(&self, room: &str) -> PathBuf {
        self.state
            .join("scratchpads")
            .join(crate::digest::sha256_hex(room))
    }

    fn add(&self, room: &str, input: &str, write: bool, project: bool) -> Result<(), String> {
        let given = Path::new(input);
        if !given.is_absolute()
            || given
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("Enter an absolute folder path without '..'.".into());
        }
        let path = given
            .canonicalize()
            .map_err(|_| "Cannot open that folder.")?;
        if !path.is_dir() {
            return Err("Choose an existing folder.".into());
        }
        let overlaps = |other: &Path| path.starts_with(other) || other.starts_with(&path);
        if overlaps(&self.root) || overlaps(&self.private) || overlaps(&self.state) {
            return Err(
                "Choose a separate folder outside the workspace and RoomKit's private storage."
                    .into(),
            );
        }
        let mut doc = self.settings()?;
        let mut next = doc.value.clone();
        let rooms = next
            .rooms
            .iter()
            .filter(|(id, _)| project || id.as_str() == room);
        if next
            .project
            .values()
            .chain(rooms.flat_map(|(_, r)| r.folders.values()))
            .any(|g| overlaps(&g.path))
        {
            return Err(
                "This folder overlaps an existing grant. Remove that grant to change its access."
                    .into(),
            );
        }
        let grants = if project {
            &mut next.project
        } else {
            &mut next.rooms.entry(room.into()).or_default().folders
        };
        grants.insert(
            uuid::Uuid::new_v4().to_string(),
            Grant {
                path,
                given: given.into(),
                write,
            },
        );
        doc.save(next)
    }

    fn restrict(&self, room: &str, restricted: bool) -> Result<(), String> {
        let mut doc = self.settings()?;
        let mut next = doc.value.clone();
        next.rooms.entry(room.into()).or_default().project_only = restricted;
        doc.save(next)
    }

    fn scope(&self, room: Option<&str>, write: bool) -> Result<(Scope, Option<FileLease>), String> {
        let mut extra = Vec::new();
        let mut lease = None;
        if let Some(id) = room {
            let doc = self.settings()?;
            let current = doc.value.rooms.get(id);
            if !current.is_some_and(|r| r.project_only) {
                extra.extend(
                    doc.value
                        .project
                        .values()
                        .chain(current.into_iter().flat_map(|r| r.folders.values()))
                        .filter(|grant| !write || grant.write)
                        .map(|grant| (grant.path.clone(), grant.given.clone())),
                );
                if current.is_some_and(|r| r.scratch) {
                    let scratch = self.scratch(id);
                    lease = Some(
                        directory::open(&scratch)
                            .and_then(FileLease::shared)
                            .map_err(|e| {
                                format!(
                                    "Cannot use the conversation scratchpad: {e}. Check /access."
                                )
                            })?,
                    );
                    extra.push((scratch.clone(), scratch));
                }
            }
        }
        Ok((
            Scope {
                roots: extra,
                excluded: vec![self.private.clone(), self.state.clone()],
            },
            lease,
        ))
    }

    pub(crate) fn note(&self, room: &str) -> String {
        let Ok(doc) = self.settings() else {
            return "File access settings are unavailable. Check /access.".into();
        };
        let current = doc.value.rooms.get(room);
        if current.is_some_and(|r| r.project_only) {
            return "Native file access is restricted to the project for this conversation.".into();
        }
        let mut lines = Vec::new();
        for grant in doc
            .value
            .project
            .values()
            .chain(current.into_iter().flat_map(|r| r.folders.values()))
        {
            let mode = if grant.write {
                "read/write"
            } else {
                "read only"
            };
            lines.push(format!("{mode}: {:?}", grant.path));
        }
        if current.is_some_and(|r| r.scratch) {
            lines.push(format!(
                "private conversation scratchpad (read/write): {:?}",
                self.scratch(room)
            ));
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "Additional folders authorized for native file tools (use absolute paths):\n{}",
            lines.join("\n")
        )
    }

    pub(crate) fn erase(&self, room: &str) -> Result<(), String> {
        let mut doc = self.settings()?;
        self.remove_scratch(room)?;
        if doc.value.rooms.contains_key(room) {
            let mut next = doc.value.clone();
            next.rooms.remove(room);
            doc.save(next)?;
        }
        crate::sync::lock(&self.forms).remove(room);
        Ok(())
    }
}
