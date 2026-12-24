//! Native file-tool access. The host selects grants; the engine supplies the room.
mod panel;
mod preview;
mod scratch;
#[cfg(test)]
mod tests;
mod tools;

use crate::resolve::Resolve;
use crate::storage::{FileLease, document::Document};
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
    temporary_scratch: bool,
    #[serde(default)]
    project_only: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Settings {
    project: BTreeMap<String, Grant>,
    rooms: BTreeMap<String, Room>,
}

pub(crate) struct Scope {
    /// The same snapshot's read grants, used for the source of a copy.
    pub readable: Vec<(PathBuf, PathBuf)>,
    pub roots: Vec<(PathBuf, PathBuf)>,
    pub excluded: Vec<PathBuf>,
}

pub(crate) struct FileAccess {
    root: PathBuf,
    state: PathBuf,
    private: PathBuf,
    temp_parent: PathBuf,
    temp_display: PathBuf,
    forms: Mutex<BTreeMap<String, String>>,
}

impl FileAccess {
    pub fn new(root: &Path, state: &Path, private: &Path) -> std::io::Result<Self> {
        if cfg!(windows) {
            Self::with_temp(root, state, private, &std::env::temp_dir())
        } else {
            Self::with_temp(root, state, private, Path::new("/tmp"))
        }
    }

    fn with_temp(root: &Path, state: &Path, private: &Path, temp: &Path) -> std::io::Result<Self> {
        Ok(Self {
            temp_parent: temp.resolved()?,
            temp_display: temp.join("roomkit-code"),
            root: root.resolved()?,
            state: state.resolved()?,
            private: private.resolved()?,
            forms: Mutex::default(),
        })
    }

    fn settings(&self) -> Result<Document<Settings>, String> {
        Document::load(self.state.join("file-access.json"))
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
        let path = given.resolved().map_err(|_| "Cannot open that folder.")?;
        if !path.is_dir() {
            return Err("Choose an existing folder.".into());
        }
        let overlaps = |other: &Path| path.starts_with(other) || other.starts_with(&path);
        if overlaps(&self.root)
            || overlaps(&self.private)
            || overlaps(&self.state)
            || path.starts_with(self.temp_parent.join("roomkit-code"))
        {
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
        let mut readable = Vec::new();
        let mut lease = None;
        let temporary_storage = self.temp_parent.join("roomkit-code");
        if let Some(id) = room {
            let doc = self.scratch_settings(id)?;
            let current = doc.value.rooms.get(id);
            if !current.is_some_and(|r| r.project_only) {
                for grant in doc
                    .value
                    .project
                    .values()
                    .chain(current.into_iter().flat_map(|r| r.folders.values()))
                    .filter(|g| !g.path.starts_with(&temporary_storage))
                {
                    let root = (grant.path.clone(), grant.given.clone());
                    if write {
                        readable.push(root.clone());
                    }
                    if !write || grant.write {
                        extra.push(root);
                    }
                }
                if let Some(current) = current.filter(|r| r.scratch) {
                    let scratch = self.scratch(id, current.temporary_scratch);
                    lease = Some(scratch.open_current().and_then(|dir| dir.share()).map_err(
                        |e| format!("Cannot use the conversation scratchpad: {e}. Check /access."),
                    )?);
                    let root = (scratch.path(true), scratch.path(false));
                    if write {
                        readable.push(root.clone());
                    }
                    extra.push(root);
                }
            }
        }
        Ok((
            Scope {
                roots: extra,
                readable,
                excluded: vec![self.private.clone(), self.state.clone(), temporary_storage],
            },
            lease,
        ))
    }

    pub(crate) fn note(&self, room: &str) -> String {
        let Ok(doc) = self.scratch_settings(room) else {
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
        if let Some(current) = current.filter(|r| r.scratch) {
            lines.push(format!(
                "private conversation scratchpad (read/write): {:?}",
                self.scratch(room, current.temporary_scratch).path(false)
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
        self.scratch(
            room,
            doc.value
                .rooms
                .get(room)
                .is_some_and(|r| r.temporary_scratch),
        )
        .remove()?;
        if doc.value.rooms.contains_key(room) {
            let mut next = doc.value.clone();
            next.rooms.remove(room);
            doc.save(next)?;
        }
        crate::sync::lock(&self.forms).remove(room);
        Ok(())
    }
}
