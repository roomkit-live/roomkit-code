//! The Git facts reported by an executor worker.
pub(super) use roomkit_tools_coding_agent::checkout::full_sha;
#[cfg(test)]
use roomkit_tools_coding_agent::checkout::{TestCheckout, value};
use roomkit_tools_coding_agent::checkout::{git, repo};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Checkout {
    repository: PathBuf,
    branch: String,
    head: String,
    dirty: bool,
}

impl Checkout {
    pub(super) async fn sample(root: &Path) -> (Option<PathBuf>, Option<Self>) {
        let limit = Duration::from_secs(2);
        let Some(repository) = tokio::time::timeout(limit, repo(root)).await.ok().flatten() else {
            return (None, None);
        };
        // A slow status in a large tree does not prevent testing from its Git objects.
        let status = tokio::time::timeout(limit, Self::status(&repository))
            .await
            .ok()
            .flatten();
        (Some(repository), status)
    }

    async fn status(repository: &Path) -> Option<Self> {
        // Read just the headers and first changed path, even in a large dirty tree.
        let mut child = git(repository)
            .args([
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "--untracked-files=normal",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut lines = BufReader::new(child.stdout.take()?.take(16384)).lines();
        let (mut head, mut branch, mut dirty) = (None, None, false);
        while let Some(line) = lines.next_line().await.ok()? {
            if let Some(id) = line.strip_prefix("# branch.oid ") {
                head = Some(id.to_owned());
            } else if let Some(name) = line.strip_prefix("# branch.head ") {
                branch = Some(name.to_owned());
            } else if !line.starts_with("# ") {
                dirty = true;
                break;
            }
        }
        if !dirty && !child.wait().await.ok()?.success() {
            return None;
        }
        Some(Self {
            repository: repository.to_owned(),
            head: head?,
            branch: branch?,
            dirty,
        })
    }

    pub(super) fn display(&self) -> String {
        format!(
            "{} · {} · {} · {}",
            super::inventory::shown(&self.repository.to_string_lossy()),
            super::inventory::shown(&self.branch),
            super::inventory::shown(&self.head),
            if self.dirty { "dirty" } else { "clean" }
        )
    }
}

#[cfg(test)]
mod tests;
