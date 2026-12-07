//! Local model selection, download progress and shared llama.cpp runtimes.
pub(crate) mod cache;
mod downloads;
mod effort;
mod generation;
pub(crate) use effort::EffortLevels;
pub(crate) use generation::Generation;
pub(crate) mod hub;
mod label;
pub(crate) mod mirai;
mod observation;
pub(crate) use label::{display_name, gguf_identity};
pub(crate) use runtime::{connection_binary, resolve};
mod projector;
mod provider;
mod runtime;
mod transfer;
pub(crate) use provider::Local;

use crate::profiles::model::{Agent, Provider};
use roomkit_ai::AiProvider;
use roomkit_providers_llamacpp::{LlamaCpp, LlamaCppConfig};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, Weak},
};

pub(crate) fn check_installation(
    model: &str,
    workspace: &Path,
    configured: Option<&Path>,
) -> Result<(), String> {
    runtime::resolve(model, workspace)?;
    runtime::binary(model, configured)?;
    Ok(())
}

pub(crate) const CONTEXT_HINT: &str = "In /model, raise Agent context capacity";
pub(crate) const DEFAULT_CONTEXT: u32 = 16_384;

pub(crate) fn validate_thinking_budget(
    provider: crate::providers::ProviderKind,
    thinking: Option<u32>,
    output: Option<u32>,
) -> Result<(), String> {
    let Some(thinking) = thinking else {
        return Ok(());
    };
    if provider != crate::providers::ProviderKind::LlamaCpp {
        return Err("Reasoning budget in tokens requires a llama.cpp connection".into());
    }
    let output = output.unwrap_or_else(|| LlamaCppConfig::default().max_tokens);
    if thinking >= output {
        return Err(format!(
            "Reasoning budget must be less than the output budget ({output} tokens)"
        ));
    }
    if thinking > i32::MAX as u32 {
        return Err("Reasoning budget exceeds the llama.cpp token limit".into());
    }
    Ok(())
}

pub(crate) struct LoadedModel {
    pub(crate) server: Arc<LlamaCpp>,
    // A second instance cannot unlink weights that this llama-server has mapped.
    _weights: Option<crate::storage::FileLease>,
}
type ActiveServer = Arc<tokio::sync::RwLock<Option<LoadedModel>>>;

#[derive(Default)]
struct Servers(Mutex<HashMap<String, Weak<LlamaCpp>>>);

impl Servers {
    fn get(&self, config: LlamaCppConfig) -> Result<Arc<LlamaCpp>, String> {
        let key = serde_json::to_string(&config).map_err(|e| e.to_string())?;
        let mut servers = crate::sync::lock(&self.0);
        servers.retain(|_, server| server.strong_count() > 0);
        let server = match servers.get(&key).and_then(Weak::upgrade) {
            Some(server) => server,
            None => {
                let server = Arc::new(LlamaCpp::new(config).map_err(|e| e.to_string())?);
                servers.insert(key, Arc::downgrade(&server));
                server
            }
        };
        Ok(server)
    }
}

#[derive(Default)]
pub(crate) struct LocalModels {
    active: ActiveServer,
    stop: tokio_util::sync::CancellationToken,
    servers: Arc<Servers>,
    pub downloads: Arc<downloads::Downloads>,
}

impl LocalModels {
    pub async fn provider(
        &self,
        profile: &Agent,
        connection: &Provider,
        workspace: &Path,
        diagnostics: Arc<crate::diagnostics::Diagnostics>,
    ) -> Result<Local, String> {
        if profile.global
            && profile.model.ends_with(".gguf")
            && Path::new(&profile.model).is_relative()
            && !profile.model.starts_with("~/")
            && !profile.model.starts_with("hf://")
        {
            return Err("Global agents require an absolute GGUF path, a home-relative path, or a model from the library.".into());
        }
        let model = runtime::resolve(&profile.model, workspace)?;
        let mut config = LlamaCppConfig::new(model);
        let generation = profile
            .llama_generation
            .get(&profile.model)
            .cloned()
            .unwrap_or_default();
        generation.configure_server(&mut config);
        let (binary, managed) =
            runtime::binary(&profile.model, connection.llama_binary.as_deref())?;
        config.binary = binary.clone();
        let fork = binary.filter(|_| managed);
        config.context_size = profile
            .context_window
            .map(u32::try_from)
            .transpose()
            .map_err(|_| "Invalid context size")?
            .unwrap_or(DEFAULT_CONTEXT);
        config.timeout = std::time::Duration::from_secs(connection.timeout_seconds);
        let max_tokens = profile.max_output_tokens.unwrap_or(config.max_tokens);
        let timeout = config.timeout;
        let report =
            observation::Reporter::new(diagnostics, &profile.id, config.context_size, max_tokens);
        let projector = profile
            .vision
            .then(|| projector::Projector::new(config.clone(), self.servers.clone(), max_tokens))
            .transpose()?
            .map(Arc::new);
        let server = self.servers.get(config)?;
        Ok(Local {
            active: self.active.clone(),
            report,
            wire: Arc::new(generation.wire(&server, max_tokens, timeout)?),
            generation,
            model: profile.model.clone(),
            stop: self.stop.clone(),
            inner: server,
            projector,
            fork,
        })
    }

    pub(crate) async fn removal_guard(
        &self,
    ) -> tokio::sync::RwLockReadGuard<'_, Option<LoadedModel>> {
        self.active.read().await
    }

    pub fn cancel_preparation(&self) {
        self.stop.cancel();
        self.downloads.stop();
    }

    pub async fn close(&self) {
        self.downloads.join().await;
        if let Some(server) = self.active.write().await.take() {
            server.server.close().await;
        }
    }
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static TEST_HUB: (url::Url, std::path::PathBuf);
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B"),
        1000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}
