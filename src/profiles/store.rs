//! Coordinate edits that span several profile documents.
use crate::storage::FileLease;
use std::path::Path;

/// Serialize cross-document profile edits, including provider reference checks.
pub(super) fn edit_lease(root: &Path) -> Result<FileLease, String> {
    FileLease::exclusive(edit_file(root)?)
        .map_err(|_| "Profiles are being edited elsewhere; retry shortly".into())
}

pub(super) async fn load_lease(root: &Path) -> Result<FileLease, String> {
    FileLease::exclusive_async(edit_file(root)?)
        .await
        .map_err(|_| "Profiles are being edited elsewhere; retry shortly".into())
}

fn edit_file(root: &Path) -> Result<std::fs::File, String> {
    crate::storage::private_file(&root.join("profiles.lock"))
        .map_err(|_| "Cannot open profile edit lock".into())
}
