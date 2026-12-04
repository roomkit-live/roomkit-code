//! Exact model files in the Hugging Face Hub cache shared with other clients.
mod locks;
mod remove;
use super::hub::{Asset, Hub, ModelFile, Variant, shard};
use crate::storage::directory;
use rustix::fs::{self as at, AtFlags, OFlags};
use std::io::Write;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) struct Cache(pub PathBuf);

impl Cache {
    pub fn locate() -> Result<Self, String> {
        #[cfg(test)]
        if let Ok(path) = super::TEST_HUB.try_with(|(_, path)| path.clone()) {
            return Ok(Self(path));
        }
        let absolute = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let path = absolute("HF_HUB_CACHE")
            .or_else(|| absolute("HUGGINGFACE_HUB_CACHE"))
            .or_else(|| absolute("HF_HOME").map(|p| p.join("hub")))
            .or_else(|| absolute("XDG_CACHE_HOME").map(|p| p.join("huggingface/hub")))
            .or_else(|| std::env::home_dir().map(|p| p.join(".cache/huggingface/hub")))
            .ok_or("Cannot locate the Hugging Face cache")?;
        Ok(Self(path))
    }

    fn repository(&self, repo: &str) -> PathBuf {
        self.0.join(format!("models--{}", repo.replace('/', "--")))
    }

    pub(super) fn snapshot_root(&self, file: &ModelFile) -> PathBuf {
        self.repository(&file.repo)
            .join("snapshots")
            .join(&file.revision)
    }

    pub fn path(&self, file: &ModelFile) -> PathBuf {
        self.snapshot_root(file).join(&file.name)
    }

    pub fn installed(&self, file: &ModelFile) -> bool {
        let path = self.path(file);
        if !path.is_file() {
            return false;
        }
        match shard(&file.name) {
            Some((base, 1, count)) if (1..=1024).contains(&count) => (2..=count).all(|n| {
                self.path(&ModelFile {
                    name: format!("{base}-{n:05}-of-{count:05}.gguf"),
                    ..file.clone()
                })
                .is_file()
            }),
            Some(_) => false,
            None => true,
        }
    }

    /// Resolve a shorthand against a cached quantization before delegating to llama-server.
    pub fn reference(&self, value: &str) -> Option<PathBuf> {
        let (repo, quant) = value.split_once(':').unwrap_or((value, "Q4_K_M"));
        if !super::hub::valid_repo(repo) || quant.is_empty() {
            return None;
        }
        let root = self.repository(repo);
        let main = fs::read_to_string(root.join("refs/main")).unwrap_or_default();
        let mut snapshots: Vec<_> = directories(&root.join("snapshots")).collect();
        snapshots.sort_by_key(|p| {
            (
                p.file_name().and_then(|n| n.to_str()) != Some(main.trim()),
                p.clone(),
            )
        });
        let wanted = quant.to_ascii_lowercase();
        for snapshot in snapshots {
            let rev = snapshot.file_name()?.to_str()?;
            let mut models = Vec::new();
            self.scan(repo, rev, &snapshot, &snapshot, &mut models);
            models.sort_by(|a, b| a.name.cmp(&b.name));
            for model in models {
                let name = shard(&model.name)
                    .map_or_else(|| model.name.trim_end_matches(".gguf"), |(base, _, _)| base);
                if name
                    .to_ascii_lowercase()
                    .strip_suffix(&wanted)
                    .is_some_and(|prefix| {
                        prefix.is_empty() || prefix.ends_with(['-', '_', '.', '/'])
                    })
                {
                    return Some(self.path(&model));
                }
            }
        }
        None
    }

    pub fn models(&self) -> Vec<ModelFile> {
        let mut found = Vec::new();
        for dir in directories(&self.0) {
            let Some(repo) = dir
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|n| n.strip_prefix("models--"))
                .map(|n| n.replace("--", "/"))
            else {
                continue;
            };
            if !super::hub::valid_repo(&repo) {
                continue;
            }
            for snapshot in directories(&dir.join("snapshots")) {
                let Some(rev) = snapshot.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                self.scan(&repo, rev, &snapshot, &snapshot, &mut found);
            }
        }
        found.sort_by_key(ModelFile::id);
        found
    }

    fn scan(&self, repo: &str, rev: &str, root: &Path, dir: &Path, found: &mut Vec<ModelFile>) {
        if found.len() >= 256 {
            return;
        }
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                if rel.components().count() < 8 {
                    self.scan(repo, rev, root, &path, found);
                }
            } else if let Some(file) = rel.to_str().and_then(|n| ModelFile::new(repo, rev, n))
                && !file.name.to_ascii_lowercase().contains("mmproj")
                && self.installed(&file)
                && file.id().len() <= 256
            {
                found.push(file);
            }
            if found.len() >= 256 {
                break;
            }
        }
    }

    pub async fn download(
        &self,
        hub: &Hub,
        model: &Variant,
        cancel: &tokio_util::sync::CancellationToken,
        progress: impl Fn(u64),
    ) -> Result<(), String> {
        fs::create_dir_all(&self.0).map_err(io)?;
        let cache = directory::open(&self.0.canonicalize().map_err(io)?).map_err(io)?;
        let repo = format!("models--{}", model.first.repo.replace('/', "--"));
        let root = directory::descend(&cache, Path::new(&repo), true).map_err(io)?;
        let blobs = directory::descend(&root, Path::new("blobs"), true).map_err(io)?;
        let _locks = self.reserve_blobs(model, cancel).await?;
        tokio::select! {
            biased;
            () = cancel.cancelled() => {
                self.discard_partial(model, &blobs)?;
                Err("Download cancelled".into())
            }
            result = self.fetch_and_publish(hub, model, &root, &blobs, progress) => result,
        }
    }

    async fn fetch_and_publish(
        &self,
        hub: &Hub,
        model: &Variant,
        root: &fs::File,
        blobs: &fs::File,
        progress: impl Fn(u64),
    ) -> Result<(), String> {
        let mut done = 0;
        for file in &model.files {
            super::transfer::ensure_blob(hub, file, blobs, |bytes| progress(done + bytes)).await?;
            done += file.size;
            progress(done);
        }
        let main = hub.is_main(&model.first).await.unwrap_or(false);
        // Publish the first shard last: a model is selectable only once all its files exist.
        for file in model.files.iter().rev() {
            publish_link(root, file)?;
        }
        if main {
            let refs = directory::descend(root, Path::new("refs"), true).map_err(io)?;
            publish_entry(&refs, "main".as_ref(), |temp| {
                let mut file = directory::file(
                    &refs,
                    temp.as_ref(),
                    OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY,
                )?;
                file.write_all(model.first.revision.as_bytes())
            })?;
        }
        Ok(())
    }
}

fn publish_entry(
    parent: &fs::File,
    name: &std::ffi::OsStr,
    write: impl FnOnce(&str) -> std::io::Result<()>,
) -> Result<(), String> {
    let temp = format!(".roomkit-{}", uuid::Uuid::new_v4());
    let result = write(&temp).and_then(|()| Ok(at::renameat(parent, &temp, parent, name)?));
    if result.is_err() {
        let _ = at::unlinkat(parent, &temp, AtFlags::empty());
    }
    result.map_err(io)
}

fn publish_link(root: &fs::File, asset: &Asset) -> Result<(), String> {
    let path = Path::new("snapshots")
        .join(&asset.file.revision)
        .join(&asset.file.name);
    let parent = directory::descend(root, path.parent().ok_or("Invalid snapshot path")?, true)
        .map_err(io)?;
    let name = path.file_name().ok_or("Invalid model name")?;
    let depth = Path::new(&asset.file.name).components().count() + 1;
    let target: PathBuf = std::iter::repeat_n("..", depth)
        .chain(["blobs", asset.sha.as_str()])
        .collect();
    publish_entry(&parent, name, |temp| {
        Ok(at::symlinkat(&target, &parent, temp)?)
    })
}

fn directories(path: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}
pub(super) fn io(error: std::io::Error) -> String {
    format!("Hugging Face cache: {error}")
}

#[cfg(test)]
mod download_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn downloads_require_real_blob_directories_and_regular_partial_files() -> crate::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let cache = Cache(temp.path().to_owned());
        let hub = Hub::at("http://127.0.0.1:1".parse()?)?;
        let file =
            ModelFile::new("fixture/model", &"1".repeat(40), "weights.gguf").ok_or("file")?;
        let sha = crate::digest::sha256_hex("data");
        let model = Variant {
            first: file.clone(),
            size: 4,
            files: vec![Asset {
                file,
                size: 4,
                sha: sha.clone(),
            }],
        };
        let repo = cache.repository(&model.first.repo);
        fs::create_dir(&repo)?;
        let blobs = repo.join("blobs");
        symlink(other.path(), &blobs)?;
        let cancel = CancellationToken::new();
        assert!(cache.download(&hub, &model, &cancel, |_| ()).await.is_err());
        assert_eq!(fs::read_dir(other.path())?.count(), 0);
        fs::remove_file(&blobs)?;
        fs::create_dir(&blobs)?;
        let existing = other.path().join("existing");
        fs::write(&existing, "data")?;
        symlink(&existing, blobs.join(format!("{sha}.incomplete")))?;
        assert!(cache.download(&hub, &model, &cancel, |_| ()).await.is_err());
        assert!(!blobs.join(&sha).exists());
        assert_eq!(fs::read(&existing)?, b"data");
        Ok(())
    }
}
