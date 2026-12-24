//! Only explicitly supported model families select the separately installed OVH fork.
use super::{cache::Cache, hub::ModelFile};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;

const REVISION: &str = "55c22dca0c987f247c21b427c3b3a09e1a28187f";

pub(crate) fn resolve(model: &str, workspace: &Path) -> Result<String, String> {
    if model.starts_with("hf://") {
        let file = ModelFile::parse(model).ok_or("Invalid Hugging Face model selection")?;
        let cache = Cache::locate()?;
        if !cache.installed(&file) {
            return Err("The model file is missing. Download it again in /models or choose another with /model.".into());
        }
        return Ok(cache.path(&file).to_string_lossy().into_owned());
    }
    if model.ends_with(".gguf") {
        let path = if let Some(rel) = model.strip_prefix("~/") {
            std::env::home_dir()
                .ok_or("Cannot resolve the model's home directory")?
                .join(rel)
        } else {
            workspace.join(model)
        };
        if !path.is_file() {
            return Err(format!("GGUF file does not exist: {}", path.display()));
        }
        return Ok(path.to_string_lossy().into_owned());
    }
    if let Some(path) = Cache::locate()?.reference(model) {
        return Ok(path.to_string_lossy().into_owned());
    }
    Ok(model.into())
}

fn needs_ovh(model: &str) -> bool {
    let repo = model
        .strip_prefix("hf://")
        .unwrap_or(model)
        .split(['@', ':'])
        .next()
        .unwrap_or("");
    if [
        "Tutanka01/CodeLALA-v1-7A1B-GGUF",
        "OVHaiLLM/Olala-v1.0-mini-7A1B-GGUF",
    ]
    .iter()
    .any(|r| repo.eq_ignore_ascii_case(r))
    {
        return true;
    }
    let name = model.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    name.ends_with(".gguf")
        && (name.starts_with("codelala-v1-7a1b-") || name.starts_with("olala-v1.0-mini-7a1b-"))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use rustix::fs::{Access, AtFlags, CWD, accessat};
    accessat(CWD, path, Access::EXEC_OK, AtFlags::empty()).is_ok()
}

#[cfg(windows)]
fn executable(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

fn check_binary(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_file() || !executable(path) {
        return Err(format!(
            "Expected an absolute path to an executable llama-server file, got {}. Check the executable in /providers.",
            path.display()
        ));
    }
    Ok(())
}

pub(crate) fn connection_binary(value: &str) -> Result<Option<PathBuf>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let path = if let Some(relative) = value.strip_prefix("~/") {
        std::env::home_dir()
            .ok_or("Cannot resolve the llama-server home directory")?
            .join(relative)
    } else {
        PathBuf::from(value)
    };
    check_binary(&path)?;
    Ok(Some(path))
}

pub(super) fn binary(
    model: &str,
    configured: Option<&Path>,
) -> Result<(Option<PathBuf>, bool), String> {
    if let Some(path) = configured {
        check_binary(path)?;
        return Ok((Some(path.to_owned()), false));
    }
    if let Some(value) = std::env::var_os("ROOMKIT_LLAMA_BINARY").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        check_binary(&path).map_err(|e| format!("ROOMKIT_LLAMA_BINARY: {e}"))?;
        return Ok((Some(path), false));
    }
    if !needs_ovh(model) {
        return Ok((None, false));
    }
    if cfg!(windows) {
        return Err("This model needs OVH's version of llama.cpp, which RoomKit Code does not build on Windows. Build it yourself, then select its llama-server.exe in /providers.".into());
    }
    let root = crate::config::default_state_dir()
        .ok_or("Cannot locate per-user runtime storage")?
        .join("runtimes/ovh-llama.cpp")
        .join(REVISION);
    let path = root.join("bin/llama-server");
    Ok((Some(path), true))
}

pub(super) async fn ensure(path: &Path) -> Result<(), String> {
    if path.is_file() {
        return Ok(());
    }
    let root = path
        .parent()
        .and_then(Path::parent)
        .ok_or("Invalid runtime destination")?;
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("build.lock"))
        .map_err(|e| e.to_string())?;
    loop {
        match crate::storage::try_lock_exclusive(&lock) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    if !path.is_file() {
        build(root, path, include_str!("install-ovh.sh")).await?;
    }
    Ok(())
}

// Git, CMake and their children inherit a private process group. Dropping the
// in-flight request stops the full build before releasing its lock and staging area.
#[cfg(unix)]
struct BuildGroup(Option<rustix::process::Pid>);
#[cfg(unix)]
impl Drop for BuildGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

// Git fetches public sources and CMake locates the host toolchain and GPU.
#[cfg(unix)]
fn build_shell() -> tokio::process::Command {
    const BUILD_ENV: &[&str] = &[
        "PATH",
        "HOME",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
        "all_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "GIT_SSL_CAINFO",
        "CURL_CA_BUNDLE",
        "CC",
        "CXX",
        "CFLAGS",
        "CXXFLAGS",
        "CPPFLAGS",
        "LDFLAGS",
        "CMAKE_PREFIX_PATH",
        "CMAKE_GENERATOR",
        "CMAKE_TOOLCHAIN_FILE",
        "PKG_CONFIG_PATH",
        "LD_LIBRARY_PATH",
        "DYLD_LIBRARY_PATH",
        "DYLD_FALLBACK_LIBRARY_PATH",
        "CUDACXX",
        "CUDAHOSTCXX",
        "CUDA_HOME",
        "CUDA_PATH",
        "CUDA_VISIBLE_DEVICES",
        "SDKROOT",
        "DEVELOPER_DIR",
        "MACOSX_DEPLOYMENT_TARGET",
        "XDG_CACHE_HOME",
    ];
    let mut cmd = tokio::process::Command::new("sh");
    cmd.env_clear().envs(
        BUILD_ENV
            .iter()
            .filter_map(|&name| std::env::var_os(name).map(|value| (name, value))),
    );
    cmd
}

#[cfg(unix)]
struct BuildDirectory(Option<tempfile::TempDir>);
#[cfg(unix)]
impl Drop for BuildDirectory {
    fn drop(&mut self) {
        crate::sync::blocking(|| drop(self.0.take()));
    }
}
/// Never asked for: [`binary`] refuses the models that need it.
#[cfg(windows)]
async fn build(_: &Path, _: &Path, _: &str) -> Result<(), String> {
    Err("RoomKit Code does not build llama.cpp on Windows.".into())
}

#[cfg(unix)]
async fn build(root: &Path, path: &Path, script: &str) -> Result<(), String> {
    let stage = tempfile::Builder::new()
        .prefix(".build-")
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    let cwd = stage.path().to_owned();
    let _cleanup = BuildDirectory(Some(stage));
    let log = tempfile::Builder::new()
        .prefix("build-")
        .suffix(".log")
        .tempfile_in(root)
        .map_err(|e| e.to_string())?;
    let output = log.reopen().map_err(|e| e.to_string())?;
    let mut child = build_shell()
        .current_dir(cwd)
        .args(["-c", script, "install-ovh"])
        .arg(path)
        .arg(REVISION)
        .stdin(Stdio::null())
        .stderr(output.try_clone().map_err(|e| e.to_string())?)
        .stdout(output)
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Could not start the OVH runtime build: {e}"))?;
    let mut group = BuildGroup(
        child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(rustix::process::Pid::from_raw),
    );
    let status = child.wait().await;
    group.0 = None;
    let status = status.map_err(|e| e.to_string())?;
    if !status.success() {
        let (_, log_path) = log.keep().map_err(|e| e.to_string())?;
        return Err(format!(
            "Could not build the OVH llama-server. See {}",
            log_path.display()
        ));
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture failures should stop the test")]
    use super::*;
    use tokio::time::{Duration, sleep, timeout};

    #[tokio::test]
    async fn ovh_build_only_inherits_selected_environment() -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        build(
            dir.path(),
            &dir.path().join("server"),
            r#"test -n "$PATH" && test -z "${CARGO_MANIFEST_DIR+x}${ROOMKIT_EXECUTOR_REDIS_URL+x}${ROOMKIT_SESSION_GROUP_KEY+x}""#,
        )
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_ovh_build_stops_children_and_removes_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        let done = root.join("installed");
        let task = tokio::spawn(async move {
            build(
                &root,
                &root.join("installed"),
                r#"
                ( : > "$1.started"; sleep 0.5; : > "$1" ) &
                wait
            "#,
            )
            .await
        });
        timeout(Duration::from_secs(5), async {
            while !done.with_extension("started").exists() {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        sleep(Duration::from_millis(650)).await;
        assert!(!done.exists());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}
