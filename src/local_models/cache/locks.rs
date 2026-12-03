//! Locks shared with other Hub clients, held until all shards have been published.
use super::{Cache, io};
use crate::storage::directory;
use rustix::fs::OFlags;
use std::path::Path;
use std::{collections::BTreeSet, fs, time::Duration};
use tokio_util::sync::CancellationToken;

impl Cache {
    pub(super) fn blob_lock(&self, repo: &str, sha: &str) -> Result<fs::File, String> {
        let root = directory::open(&self.0.canonicalize().map_err(io)?).map_err(io)?;
        let relative = Path::new(".locks").join(format!("models--{}", repo.replace('/', "--")));
        let dir = directory::descend(&root, &relative, true).map_err(io)?;
        directory::file(
            &dir,
            format!("{sha}.lock").as_ref(),
            OFlags::CREATE | OFlags::WRONLY,
        )
        .map_err(io)
    }

    pub(super) async fn reserve_blobs(
        &self,
        model: &super::Variant,
        cancel: &CancellationToken,
    ) -> Result<Vec<crate::storage::FileLease>, String> {
        let mut locks = Vec::new();
        // Identical weights can be named in more than one variant. Every writer
        // reserves their digests once in the same order, including for cache hits.
        let hashes: BTreeSet<_> = model.files.iter().map(|a| &a.sha).collect();
        for hash in hashes {
            loop {
                match crate::storage::FileLease::exclusive(self.blob_lock(&model.first.repo, hash)?)
                {
                    Ok(lock) => {
                        locks.push(lock);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => tokio::select! {
                        () = cancel.cancelled() => return Err("Download cancelled".into()),
                        () = tokio::time::sleep(Duration::from_millis(200)) => {}
                    },
                    Err(e) => return Err(io(e)),
                }
            }
        }
        Ok(locks)
    }
}
