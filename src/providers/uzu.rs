//! Mirai model discovery and the embedded Uzu provider.
use super::{CodeProvider, ModelInfo};
use roomkit_ai::{AiContext, AiProvider, ProviderStream};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) mod worker;
use roomkit_providers_uzu::{Uzu, UzuConfig};

pub(crate) fn check_platform() -> Result<(), String> {
    Uzu::new(UzuConfig::default())
        .map(drop)
        .map_err(|e| e.to_string())
}

pub(crate) fn default_model() -> String {
    UzuConfig::default().model
}

pub(crate) fn models() -> Vec<ModelInfo> {
    Uzu::available_models()
}

/// Mirai's chat encoding determines which requests the model can accept.
#[derive(Clone, Debug, Default)]
pub(crate) struct Capabilities {
    tags: Vec<String>,
    pub(crate) context_window: Option<u64>,
}

impl From<Vec<String>> for Capabilities {
    fn from(tags: Vec<String>) -> Self {
        Self {
            tags,
            context_window: None,
        }
    }
}

impl Capabilities {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    ))]
    pub(crate) fn from_model(tags: Vec<String>, context_window: Option<u64>) -> Self {
        Self {
            tags,
            context_window,
        }
    }

    fn has(&self, tag: &str) -> bool {
        self.tags.iter().any(|value| value == tag)
    }

    pub(crate) fn vision(&self) -> bool {
        self.has("vision")
    }

    pub(crate) fn tools(&self) -> bool {
        self.has("tools") || self.has("requires_tools")
    }

    pub(crate) fn use_tools(&self, selected: bool) -> Result<bool, String> {
        if !selected && self.has("requires_tools") {
            return Err("This Mirai model requires tools. Enable a tool in /agents or select another model.".into());
        }
        Ok(selected && self.tools())
    }

    pub(crate) fn description(&self) -> String {
        let mut features = if self.has("requires_tools") {
            "Needs an enabled tool to answer."
        } else if self.tools() {
            "Can use tools to work on your project."
        } else {
            "Chat about text or code you paste."
        }
        .to_owned();
        if self.vision() {
            features.push_str(" Can read screenshots.");
        }
        if self.has("reasoning") {
            features.push_str(" Supports extended reasoning.");
        }
        features
    }

    /// Each pair is the profile value and its label in the effort picker.
    pub(crate) fn efforts(&self) -> Vec<(&'static str, &'static str)> {
        let toggle = self.has("reasoning_toggle");
        let mut choices = vec![(
            "default",
            if toggle {
                "Reasoning off (default)"
            } else {
                "Model default"
            },
        )];
        for level in ["low", "medium", "high", "xhigh"] {
            if self.has(&format!("reasoning_effort_{level}")) {
                choices.push((level, level));
            }
        }
        if toggle && choices.len() == 1 {
            // A switch-only encoding maps any positive effort to its native effort.
            choices.push(("medium", "Reasoning on"));
        }
        choices
    }

    /// Older profiles can name a positive effort on switch-only encodings.
    /// Show that as the same "Reasoning on" entry used for new profiles.
    pub(crate) fn effort_value(&self, effort: &str) -> Option<&'static str> {
        let toggle_only = self.has("reasoning_toggle")
            && !self
                .tags
                .iter()
                .any(|tag| tag.starts_with("reasoning_effort_"));
        if toggle_only && matches!(effort, "low" | "medium" | "high" | "xhigh") {
            return Some("medium");
        }
        self.efforts()
            .into_iter()
            .find_map(|(value, _)| (value == effort).then_some(value))
    }
}

type Catalogue = std::sync::Mutex<std::collections::HashMap<String, Capabilities>>;

pub(crate) struct Model {
    pub(super) native: Uzu,
    config: UzuConfig,
    known: std::sync::Arc<Catalogue>,
    inference: std::sync::Arc<Inference>,
}

#[derive(Default)]
struct Inference {
    desktop: bool,
    stop: tokio_util::sync::CancellationToken,
    active: tokio::sync::RwLock<Option<Loaded>>,
}

struct Loaded {
    config: UzuConfig,
    engine: Engine,
}

enum Engine {
    Native(Box<Uzu>),
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Worker(Box<worker::Worker>),
}

impl Loaded {
    fn matches(&self, config: &UzuConfig) -> bool {
        &self.config == config
    }
}

impl Engine {
    fn new(config: &UzuConfig, _desktop: bool) -> Result<Self, roomkit_ai::ProviderError> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if _desktop {
            return Ok(Self::Worker(Box::new(worker::Worker::new(config))));
        }
        Uzu::new(config.clone()).map(Box::new).map(Self::Native)
    }

    async fn close(&self) {
        match self {
            Self::Native(provider) => provider.close().await,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Worker(worker) => worker.close().await,
        }
    }
}

impl Inference {
    async fn acquire(
        &self,
        config: &UzuConfig,
    ) -> Result<tokio::sync::RwLockReadGuard<'_, Option<Loaded>>, roomkit_ai::ProviderError> {
        let read = self.active.read().await;
        if read.as_ref().is_some_and(|model| model.matches(config)) {
            return Ok(read);
        }
        drop(read);
        let mut active = self.active.write().await;
        if !self.stop.is_cancelled() && !active.as_ref().is_some_and(|model| model.matches(config))
        {
            if let Some(old) = active.take() {
                old.engine.close().await;
            }
            *active = Some(Loaded {
                engine: Engine::new(config, self.desktop)?,
                config: config.clone(),
            });
        }
        Ok(active.downgrade())
    }
}

impl Model {
    pub(super) fn supports_vision(&self) -> bool {
        crate::sync::lock(&self.known)
            .get(&self.config.model)
            .is_some_and(Capabilities::vision)
    }

    pub(super) fn events<'a>(&'a self, ctx: &'a AiContext) -> ProviderStream<'a> {
        Box::pin(async_stream::try_stream! {
            let active = self.inference.acquire(&self.config).await?;
            if let Some(loaded) = active.as_ref() {
                let mut stream = match &loaded.engine {
                    Engine::Native(provider) => provider.generate_structured_stream(ctx),
                    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                    Engine::Worker(worker) => worker.events(ctx),
                };
                loop {
                    let next = tokio::select! {
                        biased;
                        () = self.inference.stop.cancelled() => None,
                        event = roomkit_providers_client::items::next(&mut stream) => event,
                    };
                    let Some(event) = next else { break };
                    let event = event?;
                    // The last generation of a multi-round turn can be warm even when
                    // its first request had to prefill the entire conversation.
                    if let roomkit_ai::StreamEvent::Done(done) = &event {
                        for key in ["uzu_cache_miss", "uzu_checkpoint_restore", "uzu_checkpoint_save_failed"] {
                            if let Some(value) = done.metadata.get(key)
                                && !ctx.response_metadata.contains_key(key) {
                                ctx.response_metadata.insert(key, value.clone());
                            }
                        }
                    }
                    yield event;
                }
            }
            if self.inference.stop.is_cancelled() {
                Err(roomkit_ai::ProviderError::new("Local inference is shutting down",
                    roomkit_ai::ProviderErrorOptions { provider: "uzu".into(), ..Default::default() }))?;
            }
        })
    }
}

/// A generation must fit reasoning, the visible reply and complete tool arguments.
pub(crate) const DEFAULT_OUTPUT_BUDGET: u32 = 8192;

fn config(
    model: &str,
    max_tokens: Option<u32>,
    window: Option<u64>,
    checkpoint_dir: Option<&std::path::Path>,
) -> Result<UzuConfig, String> {
    let context_window = window
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "Uzu context window exceeds the supported token count")?;
    Ok(UzuConfig {
        context_window,
        model: model.into(),
        download_missing: false,
        persist_kv_cache: checkpoint_dir.is_some(),
        checkpoint_dir: checkpoint_dir.map(ToOwned::to_owned),
        max_tokens: max_tokens.unwrap_or(DEFAULT_OUTPUT_BUDGET),
        ..UzuConfig::default()
    })
}

/// Profile handles share a single active inference runtime across conversations.
#[derive(Default)]
pub(crate) struct Models {
    checkpoint_dir: Option<std::path::PathBuf>,
    persist_kv_cache: bool,
    inference: std::sync::Arc<Inference>,
    known: std::sync::Arc<Catalogue>,
    loaded: std::sync::Mutex<std::collections::HashMap<UzuConfig, std::sync::Weak<Model>>>,
}

impl Models {
    pub(crate) fn new(
        desktop: bool,
        checkpoint_dir: std::path::PathBuf,
        persist_kv_cache: bool,
    ) -> Self {
        Self {
            checkpoint_dir: Some(checkpoint_dir),
            persist_kv_cache,
            inference: std::sync::Arc::new(Inference {
                desktop,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    pub(crate) fn erase_checkpoint(&self, room: &str) -> std::io::Result<()> {
        let Some(path) = &self.checkpoint_dir else {
            return Ok(());
        };
        let remove = || -> std::io::Result<()> {
            let dir = crate::storage::directory::root(path)?;
            rustix::fs::unlinkat(
                dir,
                Uzu::checkpoint_filename(room),
                rustix::fs::AtFlags::empty(),
            )?;
            Ok(())
        };
        match remove() {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    pub(crate) async fn close(&self) {
        self.inference.stop.cancel();
        if let Some(loaded) = self.inference.active.write().await.take() {
            loaded.engine.close().await;
        }
    }

    pub(crate) async fn guard_removal(&self, aliases: &[String]) -> Result<impl Drop + '_, String> {
        let active = self.inference.active.read().await;
        if active
            .as_ref()
            .is_some_and(|m| aliases.contains(&m.config.model))
        {
            return Err("This checkpoint is loaded for inference. Use another model or close the application first.".into());
        }
        Ok(active)
    }

    pub(crate) fn remember(&self, id: &str, caps: &Capabilities) {
        crate::sync::lock(&self.known).insert(id.into(), caps.clone());
    }

    pub(crate) fn known(&self, id: &str) -> Option<Capabilities> {
        crate::sync::lock(&self.known).get(id).cloned()
    }

    pub(crate) async fn model_capabilities(&self, model: &str) -> Result<Capabilities, String> {
        if let Some(caps) = self.known(model) {
            return Ok(caps);
        }
        let provider = self.provider(model, None, None)?;
        self.capabilities(&provider).await
    }

    pub(crate) async fn capabilities(
        &self,
        provider: &CodeProvider,
    ) -> Result<Capabilities, String> {
        #[cfg(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", feature = "uzu-vulkan")
        ))]
        if let CodeProvider::Uzu(uzu) = provider {
            if let Some(caps) = self.known(uzu.native.model_name()) {
                return Ok(caps);
            }
            let catalogue = Uzu::new(uzu.config.clone()).map_err(|e| e.to_string())?;
            let info = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                catalogue.configured_model_info(),
            )
            .await
            .map_err(|_| "Mirai catalogue timed out. Try /models again.")?
            .map_err(|_| "Could not read this Mirai model. Select a checkpoint in /models.")?;
            let caps = Capabilities::from_model(info.capabilities, info.context_window);
            self.remember(uzu.native.model_name(), &caps);
            return Ok(caps);
        }
        let _ = provider;
        Err("Uzu model metadata is unavailable on this platform".into())
    }

    pub(crate) fn provider(
        &self,
        model: &str,
        max_tokens: Option<u32>,
        window: Option<u64>,
    ) -> Result<CodeProvider, String> {
        let checkpoint_dir = self
            .checkpoint_dir
            .as_deref()
            .filter(|_| self.persist_kv_cache);
        let config = config(model, max_tokens, window, checkpoint_dir)?;
        let mut loaded = crate::sync::lock(&self.loaded);
        loaded.retain(|_, uzu| uzu.strong_count() > 0);
        let slot = loaded.entry(config.clone()).or_default();
        if let Some(live) = slot.upgrade() {
            return Ok(CodeProvider::Uzu(live));
        }
        let live = std::sync::Arc::new(Model {
            inference: self.inference.clone(),
            known: self.known.clone(),
            native: Uzu::new(config.clone()).map_err(|e| e.to_string())?,
            config,
        });
        *slot = std::sync::Arc::downgrade(&live);
        Ok(CodeProvider::Uzu(live))
    }
}

pub(crate) async fn list_models() -> Result<Vec<ModelInfo>, String> {
    let client = Uzu::new(UzuConfig::default()).map_err(|e| e.to_string())?;
    // Listing refreshes the registry only. The built-in catalogue also works offline.
    match tokio::time::timeout(std::time::Duration::from_secs(10), client.list_models()).await {
        Ok(Ok(models)) if !models.is_empty() => Ok(models),
        _ => Ok(models()),
    }
}

pub(crate) fn text_request(ctx: &roomkit_ai::AiContext) -> roomkit_ai::AiContext {
    // A room can inject coordination tools and contain earlier turns from a coding agent.
    let mut request = ctx.clone();
    request.tools.clear();
    request.messages.retain_mut(|m| {
        if m.role == roomkit_ai::AiRole::Tool {
            return false;
        }
        if let roomkit_ai::AiMessageContent::Parts(parts) = &mut m.content {
            parts.retain(|p| {
                matches!(
                    p,
                    roomkit_ai::AiContentPart::Text(_)
                        | roomkit_ai::AiContentPart::Thinking(_)
                        | roomkit_ai::AiContentPart::Image(_)
                )
            });
            return !parts.is_empty();
        }
        true
    });
    request
}

#[cfg(test)]
mod tests {
    use super::text_request;
    use roomkit_ai::{
        AiContentPart, AiContext, AiMessage, AiMessageContent, AiRole, AiTextPart, AiTool,
        AiToolCallPart,
    };

    #[test]
    fn chat_without_tools_keeps_user_images() {
        let parts = vec![AiContentPart::Image(roomkit_ai::AiImagePart::new(
            "data:image/png;base64,AQID",
        ))];
        let ctx = AiContext {
            messages: vec![AiMessage::new(
                AiRole::User,
                AiMessageContent::Parts(parts.clone()),
            )],
            ..Default::default()
        };
        assert_eq!(
            text_request(&ctx).messages[0].content,
            AiMessageContent::Parts(parts)
        );
    }

    #[test]
    fn coding_generations_allow_room_for_tools_and_respect_fixed_limits() -> crate::Result<()> {
        let default = super::config("qwen", None, None, None)?;
        assert_eq!(default.max_tokens, 8192);
        assert_eq!(default.context_window, None);
        let custom = super::config("qwen", Some(1024), Some(1_048_576), None)?;
        assert_eq!(custom.max_tokens, 1024);
        assert_eq!(custom.context_window, Some(1_048_576));
        Ok(())
    }

    #[test]
    fn tool_support_respects_the_checkpoint_and_the_profile() -> crate::Result<()> {
        let chat = super::Capabilities::default();
        let coding = super::Capabilities::from(vec!["tools".into()]);
        let required = super::Capabilities::from(vec!["requires_tools".into()]);
        assert!(!chat.use_tools(true)?);
        assert!(!coding.use_tools(false)?);
        assert!(coding.use_tools(true)?);
        assert!(required.use_tools(false).is_err());
        assert!(required.use_tools(true)?);
        Ok(())
    }

    #[test]
    fn removes_only_the_selected_rooms_private_checkpoint() -> crate::Result<()> {
        let root = tempfile::tempdir()?;
        let models = super::Models::new(false, root.path().to_owned(), false);
        let file = |room| root.path().join(super::Uzu::checkpoint_filename(room));
        for room in ["example", "../other"] {
            std::fs::write(file(room), b"checkpoint")?;
        }
        models.erase_checkpoint("example")?;
        models.erase_checkpoint("example")?;
        assert!(!file("example").exists());
        assert!(file("../other").is_file());
        Ok(())
    }

    #[test]
    fn reasoning_controls_match_switches_and_graded_encodings() {
        let switch = super::Capabilities::from(vec!["reasoning".into(), "reasoning_toggle".into()]);
        assert_eq!(
            switch.efforts(),
            [
                ("default", "Reasoning off (default)"),
                ("medium", "Reasoning on")
            ]
        );
        assert_eq!(switch.effort_value("high"), Some("medium"));
        let graded =
            super::Capabilities::from(vec!["reasoning".into(), "reasoning_effort_high".into()]);
        assert_eq!(
            graded.efforts(),
            [("default", "Model default"), ("high", "high")]
        );
        assert_eq!(graded.effort_value("medium"), None);
        assert_eq!(super::Capabilities::default().effort_value("high"), None);
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    ))]
    #[test]
    fn agents_and_titles_reuse_the_live_model_without_a_download() -> crate::Result<()> {
        if super::check_platform().is_err() {
            return Ok(());
        }
        let models = super::Models::default();
        let id = super::default_model();
        let agent = models.provider(&id, None, None)?;
        let title = models.provider(&id, None, None)?;
        assert!(matches!((agent, title),
            (super::CodeProvider::Uzu(a), super::CodeProvider::Uzu(b)) if std::sync::Arc::ptr_eq(&a, &b)
        ));
        Ok(())
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", feature = "uzu-vulkan")
    ))]
    #[tokio::test]
    async fn switching_waits_for_active_uzu_requests_and_releases_the_previous_runtime()
    -> crate::Result<()> {
        let root = tempfile::tempdir()?;
        if super::check_platform().is_err() {
            return Ok(());
        }
        let models = super::Models::new(true, root.path().to_owned(), true);
        let first = super::config("first", None, Some(262144), None)?;
        let second = super::config("first", None, Some(1048576), None)?;
        let in_flight = models.inference.acquire(&first).await?;
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(20),
                models.inference.acquire(&second)
            )
            .await
            .is_err()
        );
        drop(in_flight);
        let current = models.inference.acquire(&second).await?;
        assert!(current.as_ref().is_some_and(|m| m.matches(&second)));
        drop(current);
        assert!(models.guard_removal(&["first".into()]).await.is_err());
        models.close().await;
        assert!(models.inference.acquire(&first).await?.is_none());
        Ok(())
    }

    #[test]
    fn a_chat_turn_sees_the_conversation_text_after_an_agent_used_tools() -> crate::Result<()> {
        let reply = AiMessage::new(
            AiRole::Assistant,
            AiMessageContent::Parts(vec![
                AiContentPart::Text(AiTextPart::new("Checking.")),
                AiContentPart::ToolCall(AiToolCallPart::new("1", "read")),
            ]),
        );
        let ctx = AiContext {
            tools: vec![AiTool::new("read", "Read a file")?],
            messages: vec![
                AiMessage::new(AiRole::User, "Hello"),
                reply,
                AiMessage::new(AiRole::Tool, "tool result"),
                AiMessage::new(AiRole::User, "Continue"),
            ],
            ..Default::default()
        };
        let request = text_request(&ctx);
        assert!(request.tools.is_empty());
        assert_eq!(
            request
                .messages
                .iter()
                .map(AiMessage::text)
                .collect::<Vec<_>>(),
            ["Hello", "Checking.", "Continue"]
        );
        assert_eq!(ctx.tools.len(), 1);
        assert_eq!(ctx.messages.len(), 4);
        Ok(())
    }
}
