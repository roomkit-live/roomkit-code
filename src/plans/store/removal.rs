//! Match retired agents by their stored scope and current agents by filename.
use super::{MAX_BYTES, Plans};
use rustix::fs::{self, AtFlags, Dir, OFlags};
use serde::Deserialize;
use std::{collections::HashSet, ffi::OsStr, io, os::unix::ffi::OsStrExt};

#[derive(Deserialize)]
struct Scope {
    room: String,
    agent: String,
}

impl Plans {
    /// Return the count of damaged records whose owner could not be determined.
    pub(crate) fn erase(&self, room: &str, agents: &[String]) -> io::Result<usize> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Plan storage unavailable"))?;
        let dir = match crate::storage::directory::root(&self.root) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let known: HashSet<_> = agents
            .iter()
            .map(|agent| self.path(room, agent))
            .collect::<Result<_, _>>()?;
        let mut owned = Vec::new();
        let mut damaged = 0;
        for entry in Dir::read_from(&dir)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            let path = self.root.join(name);
            if !plan_filename(&path) {
                continue;
            }
            if !known.contains(&path) {
                let file = match crate::storage::directory::file(&dir, name, OFlags::RDONLY) {
                    Ok(f) => f,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => {
                        damaged += 1;
                        continue;
                    }
                };
                let data = match crate::storage::read_limited(file, MAX_BYTES) {
                    Ok(data) => data,
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                        damaged += 1;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let Ok(scope) = serde_json::from_slice::<Scope>(&data) else {
                    damaged += 1;
                    continue;
                };
                if scope.room != room || self.path(room, &scope.agent)? != path {
                    continue;
                }
            }
            owned.push(entry.file_name().to_owned());
        }
        for name in owned {
            match fs::unlinkat(&dir, name, AtFlags::empty()) {
                Ok(()) | Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
        }
        self.changes.send_replace(());
        Ok(damaged)
    }
}

fn plan_filename(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext == "json")
        && path.file_stem().is_some_and(|stem| {
            let bytes = stem.as_encoded_bytes();
            bytes.len() == 64 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}
