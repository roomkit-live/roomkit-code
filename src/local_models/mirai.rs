//! The Mirai registry owns checkpoint identity, completeness and resumable file transfers.
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(crate) struct Checkpoint {
    pub repo: String,
    pub revision: String,
}

impl Checkpoint {
    pub fn id(&self) -> String {
        format!("mirai://{}@{}", self.repo, self.revision)
    }

    pub fn parse(value: &str) -> Option<Self> {
        let (repo, revision) = value.strip_prefix("mirai://")?.split_once('@')?;
        (value.len() <= 256
            && super::hub::valid_repo(repo)
            && !revision.is_empty()
            && revision
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
        .then(|| Self {
            repo: repo.into(),
            revision: revision.into(),
        })
    }
}

pub(crate) struct Entry {
    pub checkpoint: Checkpoint,
    pub bytes: u64,
    pub quantization: Option<String>,
    pub installed: bool,
    pub aliases: Vec<String>,
    pub capabilities: crate::providers::uzu::Capabilities,
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", feature = "uzu-vulkan")
))]
fn client() -> Result<roomkit_providers_uzu::Uzu, String> {
    roomkit_providers_uzu::Uzu::new(Default::default()).map_err(|e| e.to_string())
}

pub(crate) async fn models() -> Result<Vec<Entry>, String> {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    ))]
    {
        let client = client()?;
        let entries =
            tokio::time::timeout(std::time::Duration::from_secs(18), client.managed_models())
                .await
                .map_err(|_| "Mirai catalogue timed out. Try /models again.")?
                .map_err(|e| e.to_string())?;
        Ok(entries
            .into_iter()
            .map(|m| Entry {
                checkpoint: Checkpoint {
                    repo: m.id,
                    revision: m.revision,
                },
                bytes: m.bytes,
                quantization: m.quantization,
                aliases: m.aliases,
                capabilities: crate::providers::uzu::Capabilities::from_model(
                    m.capabilities,
                    m.context_window,
                ),
                installed: m.installed,
            })
            .collect())
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    )))]
    Err(unavailable())
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", feature = "uzu-vulkan")
))]
pub(super) async fn install(
    model: &Checkpoint,
    cancel: &CancellationToken,
    progress: impl Fn(u64, u64) + Send + Sync,
) -> Result<(), String> {
    client()?
        .install_model(&model.repo, &model.revision, cancel, progress)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(not(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", feature = "uzu-vulkan")
)))]
pub(super) async fn install(
    _: &Checkpoint,
    _: &CancellationToken,
    _: impl Fn(u64, u64) + Send + Sync,
) -> Result<(), String> {
    Err(unavailable())
}

#[cfg(not(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", feature = "uzu-vulkan")
)))]
fn unavailable() -> String {
    crate::providers::uzu::check_platform()
        .err()
        .unwrap_or_else(|| "This build does not include a local Uzu backend".into())
}

pub(crate) async fn remove(checkpoint: &Checkpoint) -> Result<(), String> {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    ))]
    return client()?
        .remove_model(&checkpoint.repo, &checkpoint.revision)
        .await
        .map_err(|e| e.to_string());
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    )))]
    {
        let _ = checkpoint;
        Err(unavailable())
    }
}
