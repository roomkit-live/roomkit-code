//! Application distribution policy. No model, provider, or tool participates in updates.
#[cfg(target_os = "linux")]
mod desktop_icon;
mod install;
mod net;
#[cfg(test)]
mod tests;
mod ui;

use crate::Result;
use crate::resolve::Resolve;
use install::Installation;
use net::{GitHub, Release};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const TARGET: &str = env!("ROOMKIT_BUILD_TARGET");
const MAX_BINARY: u64 = 256 * 1024 * 1024;
const INTERVAL: u64 = 24 * 60 * 60;
const NO_UPDATE: &str = "No new version available.";
const LATEST: &str = "https://github.com/roomkit-live/roomkit-code/releases/latest";

fn version(raw: &str) -> Result<[u64; 3]> {
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let parts: Vec<_> = raw.split('.').collect();
    if raw.len() > 64
        || parts.len() != 3
        || parts.iter().any(|p| {
            p.is_empty()
                || (p.len() > 1 && p.starts_with('0'))
                || !p.bytes().all(|c| c.is_ascii_digit())
        })
    {
        return Err("Expected a stable release version such as 0.1.0".into());
    }
    Ok([parts[0].parse()?, parts[1].parse()?, parts[2].parse()?])
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    checked_at: u64,
    release: Option<Release>,
}
#[derive(Default)]
struct State {
    release: Option<Release>,
    notice: Option<String>,
    panel: Option<(String, roomkit_tui::protocol::PanelSpec)>,
    pending: Option<(String, String, Action)>,
}
#[derive(Clone)]
enum Action {
    Install(Release),
    Rollback(String),
}

pub struct Updates {
    diagnostics: Arc<crate::diagnostics::Diagnostics>,
    /// This program: in a managed installation, the file of its version.
    exe: PathBuf,
    installation: Option<Installation>,
    /// A macOS application, which the person replaces with a new disk image:
    /// a program changed inside it would break its signature.
    application: bool,
    state: Mutex<State>,
    pub changes: tokio::sync::watch::Sender<()>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    stop: tokio_util::sync::CancellationToken,
    busy: Arc<tokio::sync::Mutex<()>>,
}
/// Run synchronous update work on the blocking pool and propagate its errors.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work).await?
}

impl Installation {
    async fn activate_download(
        self,
        exe: PathBuf,
        release: &Release,
        file: tempfile::TempPath,
        checksum: String,
    ) -> Result<()> {
        let version = release.number().to_owned();
        blocking(move || self.activate(&file, &version, &checksum, Some(&exe))).await
    }

    fn register_desktop_icon(&self) {
        #[cfg(target_os = "linux")]
        if let Err(error) = desktop_icon::register(&self.root()) {
            crate::stderr::say(&format!("Could not register the desktop icon: {error}"));
        }
    }
}

impl Updates {
    pub fn register_desktop_icon(&self) {
        if let Some(installation) = &self.installation {
            crate::sync::blocking(|| installation.register_desktop_icon());
        }
    }

    pub fn new(diagnostics: Arc<crate::diagnostics::Diagnostics>) -> Arc<Self> {
        let exe = std::env::current_exe().unwrap_or_default();
        let (installation, exe) = match crate::sync::blocking(|| Installation::detect(&exe)) {
            Some((installation, version)) => (Some(installation), version),
            None => (None, exe),
        };
        Arc::new(Self {
            diagnostics,
            exe,
            installation,
            application: crate::project_choice::in_app_bundle(),
            state: Mutex::new(State::default()),
            changes: tokio::sync::watch::channel(()).0,
            task: Mutex::new(None),
            stop: tokio_util::sync::CancellationToken::new(),
            busy: Arc::new(tokio::sync::Mutex::new(())),
        })
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        crate::sync::lock(&self.state)
    }
    fn record_failure(&self, error: &(dyn std::error::Error + Send + Sync + 'static)) {
        let service = error.downcast_ref::<net::ServiceError>();
        self.diagnostics.record(
            "update_failed",
            serde_json::json!({
                "stage": match service {
                    Some(e) if e.asset => "download",
                    Some(_) => "check",
                    None => "operation",
                },
                "http_status": service.and_then(|e| e.status),
            }),
            Some(&error.to_string()),
        );
    }
    fn cache(&self) -> Option<PathBuf> {
        self.installation
            .as_ref()
            .map(|i| i.root().join("update-check.json"))
    }
    fn read_cache(&self) -> Cache {
        self.cache()
            .and_then(|p| crate::storage::read_regular(&p, 1024 * 1024).ok())
            .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
            .unwrap_or_default()
    }
    async fn save_cache(&self, release: Option<Release>) {
        let Some(path) = self.cache() else {
            return;
        };
        let _ = blocking(move || {
            let cache = Cache {
                checked_at: now(),
                release,
            };
            Ok(crate::storage::write_atomic(
                &path,
                &serde_json::to_vec(&cache)?,
            )?)
        })
        .await;
    }
    pub fn start(self: &Arc<Self>, enabled: bool) {
        let told = self.installation.is_some() || self.application;
        if !enabled || !told || env!("ROOMKIT_RELEASE_BUILD") != "1" {
            return;
        }
        let cache = crate::sync::blocking(|| self.read_cache());
        if let Some(release) = cache.release.filter(|r| r.validate().is_ok()) {
            self.state().release = Some(release);
        }
        self.changes.send_replace(());
        if now()
            .checked_sub(cache.checked_at)
            .is_some_and(|age| age < INTERVAL)
        {
            return;
        }
        let Ok(guard) = self.busy.clone().try_lock_owned() else {
            return;
        };
        let this = self.clone();
        self.spawn(async move {
            let _guard = guard;
            let check = async { GitHub::new().await?.latest().await };
            if let Some(result) = this.stop.run_until_cancelled(check).await {
                this.finish_check(result).await;
            }
        });
    }

    async fn finish_check(&self, result: Result<Option<Release>>) {
        match result {
            Ok(release) => {
                self.save_cache(release.clone()).await;
                self.state().release = release;
            }
            Err(error) => {
                self.record_failure(error.as_ref());
                let previous = self.state().release.clone();
                self.save_cache(previous).await;
            }
        }
        self.changes.send_replace(());
    }

    fn spawn(&self, future: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut task = crate::sync::lock(&self.task);
        if !self.stop.is_cancelled() {
            *task = Some(tokio::spawn(future));
        }
    }
    pub async fn close(&self) {
        self.stop.cancel();
        let task = crate::sync::lock(&self.task).take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
    pub fn label(&self) -> String {
        let s = self.state();
        if let Some(notice) = &s.notice {
            return format!("v{CURRENT} · {notice}");
        }
        if let Some(release) = &s.release
            && version(release.number()).ok() > version(CURRENT).ok()
        {
            return format!("v{CURRENT} · {} available · /update", release.tag_name);
        }
        format!("v{CURRENT} · /update")
    }
}

fn confirm(yes: bool) -> Result<bool> {
    use std::io::{IsTerminal, Write};
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err("Use --yes to confirm in non-interactive mode".into());
    }
    print!("Continue? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

pub async fn cli(args: &crate::config::Cli, desktop: bool) -> Result<bool> {
    if let Some(bin) = args.install_dir.clone() {
        blocking(move || {
            if env!("ROOMKIT_RELEASE_BUILD") != "1" {
                return Err(
                    "Managed installation requires a distribution build; use the release installer"
                        .into(),
                );
            }
            std::fs::create_dir_all(&bin)?;
            let installation = Installation {
                bin: bin.resolved()?,
            };
            let exe = std::env::current_exe()?;
            let hash = install::digest(&exe)?;
            installation.activate(&exe, CURRENT, &hash, None)?;
            if desktop {
                installation.register_desktop_icon();
            }
            println!(
                "Installed RoomKit Code {CURRENT} in {}",
                installation.bin.display()
            );
            Ok(())
        })
        .await?;
        return Ok(true);
    }
    if !args.self_update && !args.rollback && !args.update_check {
        return Ok(false);
    }
    let (exe, installation) = blocking(|| {
        let exe = std::env::current_exe()?;
        let (installation, exe) = Installation::detect(&exe).ok_or("This executable is not a managed installation. Use the release installer; Cargo and package-manager binaries are never replaced")?;
        installation.ensure_current(&exe)?;
        Ok((exe, installation))
    }).await?;
    let yes = args.yes;
    if args.rollback {
        blocking(move || {
            let previous = installation.previous()?;
            println!(
                "Restore RoomKit Code {previous}? Current version: {CURRENT}. Application data is preserved."
            );
            if confirm(yes)? {
                installation.rollback(&exe, &previous)?;
                println!("Restored. Start RoomKit Code again to use the previous version.");
            }
            Ok(())
        }).await?;
    } else {
        let github = GitHub::new().await?;
        let Some(release) = github.latest().await? else {
            println!("{NO_UPDATE}");
            return Ok(true);
        };
        if version(release.number())? <= version(CURRENT)? {
            println!("{NO_UPDATE}");
            return Ok(true);
        }
        println!("Installed: {CURRENT}; latest stable: {}", release.number());
        if args.self_update && blocking(move || confirm(yes)).await? {
            let (file, checksum) = github.download(&release).await?;
            installation
                .activate_download(exe, &release, file, checksum)
                .await?;
            println!(
                "Updated. Start RoomKit Code again. Use --rollback to return to the previous binary."
            );
        }
    }
    Ok(true)
}
