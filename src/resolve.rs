//! Paths with their links resolved.

use std::{
    io,
    path::{Path, PathBuf},
};

/// A path below the project, as the file tools and the model write one: with
/// `/` on every system.
pub(crate) fn slashed(relative: &Path) -> String {
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) trait Resolve {
    /// `canonicalize`, in the form people and programs write a path: the one
    /// Windows returns starts with `\\?\`, which shells and Git refuse. Two
    /// paths are compared only once both were resolved here.
    fn resolved(&self) -> io::Result<PathBuf>;
}

impl Resolve for Path {
    fn resolved(&self) -> io::Result<PathBuf> {
        dunce::canonicalize(self)
    }
}
