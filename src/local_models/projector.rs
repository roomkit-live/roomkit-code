//! Match a llama.cpp vision projector to the selected GGUF's location and revision.
use super::{
    cache::Cache,
    hub::{Asset, Hub, ModelFile, Variant},
};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct Projector {
    pub path: PathBuf,
    download: Option<Asset>,
}

// Prefer F16 when fetching. An installed projector of any supported precision
// takes precedence over a download.
fn rank(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    let precision = name.strip_prefix("mmproj")?.strip_suffix(".gguf")?;
    match precision.strip_prefix("-model").unwrap_or(precision) {
        "-f16" => Some(0),
        "-bf16" => Some(1),
        "" => Some(2),
        "-f32" => Some(3),
        "-q8_0" => Some(4),
        _ => None,
    }
}

fn installed(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let rank = rank(entry.file_name().to_str()?)?;
            let path = entry.path();
            path.is_file().then_some((rank, path))
        })
        .min()
        .map(|(_, path)| path)
}

// Works for pinned selections, legacy repo:quant references and explicit cache paths.
fn snapshot(cache: &Cache, path: &Path) -> Option<ModelFile> {
    let mut parts = path.strip_prefix(&cache.0).ok()?.iter();
    let repo = parts
        .next()?
        .to_str()?
        .strip_prefix("models--")?
        .replace("--", "/");
    if parts.next()? != "snapshots" {
        return None;
    }
    let revision = parts.next()?.to_str()?;
    ModelFile::new(&repo, revision, parts.as_path().to_str()?)
}

fn preferred(assets: Vec<Asset>, model_dir: &Path) -> Option<Asset> {
    assets
        .into_iter()
        .filter_map(|asset| {
            let path = Path::new(&asset.file.name);
            let parent = path.parent()?;
            if parent != model_dir && parent != Path::new("") {
                return None;
            }
            let precision = rank(path.file_name()?.to_str()?)?;
            Some(((parent != model_dir, precision), asset))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, asset)| asset)
}

impl Projector {
    pub async fn resolve(weights: &Path) -> Result<Self, String> {
        let missing = "Image input requires the model's vision projector. Place the matching mmproj-F16.gguf beside the GGUF weights or disable Image input.";
        let dir = weights
            .parent()
            .filter(|p| weights.is_absolute() && p.is_dir())
            .ok_or(missing)?;
        if let Some(path) = installed(dir) {
            return Ok(Self {
                path,
                download: None,
            });
        }
        let cache = Cache::locate()?;
        let model = snapshot(&cache, weights).ok_or(missing)?;
        let in_dir = Path::new(&model.name).parent().unwrap_or(Path::new(""));
        let root = cache.snapshot_root(&model);
        if dir != root
            && let Some(path) = installed(&root)
        {
            return Ok(Self {
                path,
                download: None,
            });
        }
        let assets = Hub::public()?
            .assets(&model.repo, Some(&model.revision))
            .await
            .map_err(|e| {
                format!(
                    "Could not look up the vision projector for {}: {e}",
                    model.id()
                )
            })?;
        let asset = preferred(assets, in_dir).ok_or_else(|| format!(
            "No supported vision projector found for {}. Select a vision-capable GGUF with a matching projector or disable Image input.",
            model.id()
        ))?;
        Ok(Self {
            path: cache.path(&asset.file),
            download: Some(asset),
        })
    }

    pub async fn ensure(&self, stop: &CancellationToken) -> Result<(), String> {
        if self.path.is_file() {
            return Ok(());
        }
        let asset = self.download.as_ref().ok_or_else(|| {
            format!(
                "Restore the missing projector at {} or reopen the agent profile.",
                self.path.display()
            )
        })?;
        Cache::locate()?
            .download(
                &Hub::public()?,
                &Variant {
                    first: asset.file.clone(),
                    size: asset.size,
                    files: vec![asset.clone()],
                },
                stop,
                |_| {},
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "invalid fixtures should fail the test")]
    use super::*;

    #[test]
    fn remote_selection_prioritizes_model_directory_then_precision() {
        let asset = |name: &str| Asset {
            file: ModelFile::new("example/model", &"a".repeat(40), name).unwrap(),
            sha: "b".repeat(64),
            size: 10,
        };
        let dir = Path::new("quant");
        let root = [asset("mmproj-F32.gguf"), asset("mmproj-F16.gguf")];
        assert_eq!(
            preferred(root.to_vec(), dir).unwrap().file.name,
            "mmproj-F16.gguf"
        );
        let mut files = root.to_vec();
        files.extend([
            asset("other/mmproj-F16.gguf"),
            asset("quant/mmproj-BF16.gguf"),
        ]);
        assert_eq!(
            preferred(files, dir).unwrap().file.name,
            "quant/mmproj-BF16.gguf"
        );
        assert!(
            preferred(
                vec![asset("other/mmproj-F16.gguf"), asset("weights.gguf")],
                dir
            )
            .is_none()
        );
    }
}
