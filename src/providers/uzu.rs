//! Mirai model discovery and the embedded Metal provider.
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
pub(crate) struct Capabilities(Vec<String>);

impl From<Vec<String>> for Capabilities {
    fn from(tags: Vec<String>) -> Self {
        Self(tags)
    }
}

impl Capabilities {
    fn has(&self, tag: &str) -> bool {
        self.0.iter().any(|value| value == tag)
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
            "Requires tools"
        } else if self.tools() {
            "Tool calling"
        } else {
            "Text chat"
        }
        .to_owned();
        if self.has("reasoning") {
            features.push_str(" · reasoning");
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
                .0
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

pub(crate) struct Model {
    pub(super) native: Uzu,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    worker: Option<worker::Worker>,
}

impl Model {
    pub(super) fn events<'a>(&'a self, ctx: &'a AiContext) -> ProviderStream<'a> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(worker) = &self.worker {
            return worker.events(ctx);
        }
        self.native.generate_structured_stream(ctx)
    }
}

fn config(model: &str, max_tokens: Option<u32>) -> UzuConfig {
    let defaults = UzuConfig::default();
    UzuConfig {
        model: model.into(),
        download_missing: false,
        max_tokens: max_tokens.unwrap_or(defaults.max_tokens),
        ..defaults
    }
}

/// Live agents on the same model and budget can share the weights. The last
/// agent dropping its provider releases them, including after a model switch.
#[derive(Default)]
pub(crate) struct Models {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    desktop: bool,
    known: std::sync::Mutex<std::collections::HashMap<String, Capabilities>>,
    loaded: std::sync::Mutex<std::collections::HashMap<(String, u32), std::sync::Weak<Model>>>,
}

impl Models {
    pub(crate) fn new(_desktop: bool) -> Self {
        Self {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            desktop: _desktop,
            ..Default::default()
        }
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
        let provider = self.provider(model, None)?;
        self.capabilities(&provider).await
    }

    pub(crate) async fn capabilities(
        &self,
        provider: &CodeProvider,
    ) -> Result<Capabilities, String> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let CodeProvider::Uzu(uzu) = provider {
            let info = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                uzu.native.configured_model_info(),
            )
            .await
            .map_err(|_| "Mirai catalogue timed out. Try /models again.")?
            .map_err(|_| "Could not read this Mirai model. Select a checkpoint in /models.")?;
            let caps = Capabilities::from(info.capabilities);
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
    ) -> Result<CodeProvider, String> {
        let config = config(model, max_tokens);
        let mut loaded = crate::sync::lock(&self.loaded);
        loaded.retain(|_, uzu| uzu.strong_count() > 0);
        let slot = loaded
            .entry((config.model.clone(), config.max_tokens))
            .or_default();
        if let Some(live) = slot.upgrade() {
            return Ok(CodeProvider::Uzu(live));
        }
        let live = std::sync::Arc::new(Model {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            worker: self.desktop.then(|| worker::Worker::new(&config)),
            native: Uzu::new(config).map_err(|e| e.to_string())?,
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
                    roomkit_ai::AiContentPart::Text(_) | roomkit_ai::AiContentPart::Thinking(_)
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

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn agents_and_titles_reuse_the_live_model_without_a_download() -> crate::Result<()> {
        if super::check_platform().is_err() {
            return Ok(());
        }
        let models = super::Models::default();
        let id = super::default_model();
        let agent = models.provider(&id, None)?;
        let title = models.provider(&id, None)?;
        assert!(matches!((agent, title),
            (super::CodeProvider::Uzu(a), super::CodeProvider::Uzu(b)) if std::sync::Arc::ptr_eq(&a, &b)
        ));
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
