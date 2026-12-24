//! Match a llama.cpp vision projector to the selected GGUF's location and revision.
use super::{
    cache::Cache,
    hub::{Asset, Hub, ModelFile, Variant},
};
use crate::resolve::slashed;
use roomkit_providers_llamacpp::LlamaCppConfig;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Resolve Hub assets only when a generation actually needs a projector.
pub(super) struct Projector {
    config: LlamaCppConfig,
    servers: Arc<super::Servers>,
    max_tokens: u32,
    pub(super) prepared: tokio::sync::OnceCell<super::Local>,
}

// Prefer F16 when fetching. An installed projector of any supported precision
// takes precedence over a download.
fn rank(name: &str, weights: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    let stem = name.strip_suffix(".gguf")?;
    if matches!(stem, "mmproj" | "mmproj-model") {
        return Some(2);
    }
    let (base, precision) = stem.rsplit_once('-')?;
    if !matches!(base, "mmproj" | "mmproj-model") {
        let model = base
            .strip_prefix("mmproj-")
            .or_else(|| base.strip_suffix("-mmproj"))?;
        let normalize = |s: &str| s.to_ascii_lowercase().replace(['_', '.'], "-");
        let weights = normalize(weights);
        let model = normalize(model);
        if model.is_empty()
            || !weights
                .strip_prefix(&model)
                .is_some_and(|suffix| suffix.starts_with('-'))
        {
            return None;
        }
    }
    match precision {
        "f16" => Some(0),
        "bf16" => Some(1),
        "f32" => Some(3),
        "q8_0" => Some(4),
        "int4" => Some(5),
        _ => None,
    }
}

fn installed(dir: &Path, weights: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let rank = rank(entry.file_name().to_str()?, weights)?;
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
    ModelFile::new(&repo, revision, &slashed(parts.as_path()))
}

fn preferred(assets: Vec<Asset>, weights: &Path) -> Option<Asset> {
    let model_dir = weights.parent()?;
    let name = weights.file_name()?.to_str()?;
    assets
        .into_iter()
        .filter_map(|asset| {
            let path = Path::new(&asset.file.name);
            let parent = path.parent()?;
            if parent != model_dir && parent != Path::new("") {
                return None;
            }
            let precision = rank(path.file_name()?.to_str()?, name)?;
            Some(((parent != model_dir, precision), asset))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, asset)| asset)
}

impl Projector {
    pub(super) fn new(
        config: LlamaCppConfig,
        servers: Arc<super::Servers>,
        max_tokens: u32,
    ) -> Result<Self, String> {
        let weights = Path::new(&config.model);
        let missing = "Image input requires the model's vision projector. Place the matching mmproj-F16.gguf beside the GGUF weights or disable Image input.";
        let dir = weights
            .parent()
            .filter(|p| weights.is_absolute() && p.is_dir())
            .ok_or(missing)?;
        if installed(
            dir,
            weights
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(missing)?,
        )
        .is_none()
            && snapshot(&Cache::locate()?, weights).is_none()
        {
            return Err(missing.into());
        }
        Ok(Self {
            config,
            servers,
            max_tokens,
            prepared: Default::default(),
        })
    }

    pub(super) async fn prepare(&self, base: &super::Local) -> Result<&super::Local, String> {
        self.prepared.get_or_try_init(|| async {
            let path = tokio::select! {
                biased;
                () = base.stop.cancelled() => return Err("Local model preparation was cancelled".into()),
                result = self.resolve(&base.stop) => result?,
            };
            let mut config = self.config.clone();
            config.extra_args.extend(["--mmproj".into(), path.to_string_lossy().into_owned()]);
            let inner = self.servers.get(config)?;
            let wire = Arc::new(base.generation.wire(&inner, self.max_tokens, self.config.timeout)?);
            Ok(super::Local { inner, wire, projector: None, ..base.clone() })
        }).await
    }

    async fn resolve(&self, stop: &tokio_util::sync::CancellationToken) -> Result<PathBuf, String> {
        let weights = Path::new(&self.config.model);
        let dir = weights.parent().ok_or("Missing GGUF directory")?;
        let name = weights
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Missing GGUF filename")?;
        if let Some(path) = installed(dir, name) {
            return Ok(path);
        }
        let cache = Cache::locate()?;
        let model = snapshot(&cache, weights)
            .ok_or("Restore the matching projector beside the model weights")?;
        let root = cache.snapshot_root(&model);
        if dir != root
            && let Some(path) = installed(&root, name)
        {
            return Ok(path);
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
        let asset = preferred(assets, Path::new(&model.name)).ok_or_else(|| format!(
            "No supported vision projector found for {}. Select a vision-capable GGUF with a matching projector or disable Image input.",
            model.id()
        ))?;
        let path = cache.path(&asset.file);
        cache
            .download(
                &Hub::public()?,
                &Variant {
                    first: asset.file.clone(),
                    size: asset.size,
                    files: vec![asset],
                },
                stop,
                |_| {},
            )
            .await?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "invalid fixtures should fail the test")]
    use super::*;

    #[test]
    fn model_named_projectors_support_prefix_and_suffix_conventions() {
        assert_eq!(
            rank("mmproj-gemma-3-4b-it-F16.gguf", "gemma-3-4b-it-Q4_K.gguf"),
            Some(0)
        );
        assert_eq!(
            rank("Qwen2.5-VL-7B-mmproj-BF16.gguf", "Qwen2.5-VL-7B.gguf"),
            Some(1)
        );
        assert_eq!(
            rank("Qwen2.5-VL-7B-Q4_K_M.gguf", "Qwen2.5-VL-7B.gguf"),
            None
        );
        let glimmer = "Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf";
        assert_eq!(
            rank("mmproj-Muse-Glimmer-1.5-30B-INT4.gguf", glimmer),
            Some(5)
        );
        assert_eq!(
            rank("dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf", glimmer),
            None
        );
    }

    #[test]
    fn remote_selection_prioritizes_model_directory_then_precision() {
        let asset = |name: &str| Asset {
            file: ModelFile::new("example/model", &"a".repeat(40), name).unwrap(),
            sha: "b".repeat(64),
            size: 10,
        };
        let dir = Path::new("quant/weights.gguf");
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
