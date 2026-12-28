//! The folders opened last, for a launch that has yet to choose one.

use crate::diagnostics::Diagnostics;
use std::path::{Path, PathBuf};

const FILE: &str = "recent-projects.json";
const KEPT: usize = 12;
const MOST_BYTES: u64 = 256 * 1024;

/// Keep `project`, which a session opens. The session goes on without it.
pub(crate) fn opened(state_dir: &Path, project: &Path, diagnostics: &Diagnostics) {
    if let Err(error) = record(state_dir, project) {
        let fields = serde_json::json!({});
        diagnostics.record("recent_projects_failed", fields, Some(&error.to_string()));
    }
}

/// Put `project` first in the list. Two instances that open at once can lose
/// one of the two entries: the list only saves a search for the folder.
fn record(state_dir: &Path, project: &Path) -> std::io::Result<()> {
    let mut paths = saved(state_dir);
    paths.retain(|path| path != project);
    paths.insert(0, project.to_path_buf());
    paths.truncate(KEPT);
    // A path that is no text has no JSON form.
    let paths: Vec<&str> = paths.iter().filter_map(|path| path.to_str()).collect();
    crate::storage::write_atomic(&state_dir.join(FILE), &serde_json::to_vec(&paths)?)
}

/// The folders that still exist, the last one opened first.
pub(crate) fn list(state_dir: &Path) -> Vec<PathBuf> {
    let mut paths = saved(state_dir);
    paths.retain(|path| path.is_dir());
    paths
}

fn saved(state_dir: &Path) -> Vec<PathBuf> {
    crate::storage::read_regular(&state_dir.join(FILE), MOST_BYTES)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_last_project_comes_first_once_and_a_removed_one_is_left_out() {
        let state = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let path = projects.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        assert!(list(state.path()).is_empty());
        for name in ["one", "two", "one", "three"] {
            record(state.path(), &folder(name)).unwrap();
        }
        assert_eq!(
            list(state.path()),
            [folder("three"), folder("one"), folder("two")]
        );
        std::fs::remove_dir(projects.path().join("one")).unwrap();
        assert_eq!(list(state.path()), [folder("three"), folder("two")]);
        for index in 0..2 * KEPT {
            record(state.path(), &folder(&index.to_string())).unwrap();
        }
        assert_eq!(list(state.path()).len(), KEPT);
    }

    #[test]
    fn a_damaged_list_is_an_empty_one_and_is_replaced() {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(state.path().join(FILE), "{").unwrap();
        assert!(list(state.path()).is_empty());
        record(state.path(), state.path()).unwrap();
        assert_eq!(list(state.path()), [state.path()]);
    }
}
