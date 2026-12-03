//! The embedded Mirai catalogue and text-only Metal provider.
use super::{CodeProvider, ModelInfo};
#[cfg(feature = "uzu")]
use roomkit_ai::AiProvider;
#[cfg(feature = "uzu")]
use roomkit_providers_uzu::{Uzu, UzuConfig};

pub(crate) fn check_platform() -> Result<(), String> {
    #[cfg(feature = "uzu")]
    return Uzu::new(UzuConfig::default())
        .map(drop)
        .map_err(|e| e.to_string());
    #[cfg(not(feature = "uzu"))]
    Err(unavailable())
}

pub(crate) fn default_model() -> String {
    #[cfg(feature = "uzu")]
    return UzuConfig::default().model;
    #[cfg(not(feature = "uzu"))]
    String::new()
}

pub(crate) fn models() -> Vec<ModelInfo> {
    #[cfg(feature = "uzu")]
    return Uzu::available_models();
    #[cfg(not(feature = "uzu"))]
    Vec::new()
}

/// Live agents on the same model and budget can share the weights. The last
/// agent dropping its provider releases them, including after a model switch.
#[derive(Default)]
pub(crate) struct Models {
    #[cfg(feature = "uzu")]
    loaded: std::sync::Mutex<std::collections::HashMap<(String, u32), std::sync::Weak<Uzu>>>,
}

impl Models {
    #[cfg(feature = "uzu")]
    pub(crate) fn provider(
        &self,
        model: &str,
        max_tokens: Option<u32>,
    ) -> Result<CodeProvider, String> {
        let mut config = UzuConfig {
            model: model.into(),
            download_missing: false,
            ..UzuConfig::default()
        };
        if let Some(limit) = max_tokens {
            config.max_tokens = limit;
        }
        let mut loaded = crate::sync::lock(&self.loaded);
        loaded.retain(|_, uzu| uzu.strong_count() > 0);
        let slot = loaded
            .entry((config.model.clone(), config.max_tokens))
            .or_default();
        if let Some(live) = slot.upgrade() {
            return Ok(CodeProvider::Uzu(live));
        }
        let live = std::sync::Arc::new(Uzu::new(config).map_err(|e| e.to_string())?);
        *slot = std::sync::Arc::downgrade(&live);
        Ok(CodeProvider::Uzu(live))
    }

    #[cfg(not(feature = "uzu"))]
    pub(crate) fn provider(&self, _: &str, _: Option<u32>) -> Result<CodeProvider, String> {
        Err(unavailable())
    }
}

#[cfg(not(feature = "uzu"))]
fn unavailable() -> String {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "This build omits Uzu. On macOS 26.4 or later, build with --features uzu.".into()
    } else {
        "Uzu requires an Apple Silicon Mac running macOS 26.4 or later".into()
    }
}

#[cfg(feature = "uzu")]
pub(crate) async fn list_models() -> Result<Vec<ModelInfo>, String> {
    let client = Uzu::new(UzuConfig::default()).map_err(|e| e.to_string())?;
    // Listing refreshes the registry only. The built-in catalogue also works offline.
    match tokio::time::timeout(std::time::Duration::from_secs(10), client.list_models()).await {
        Ok(Ok(models)) if !models.is_empty() => Ok(models),
        _ => Ok(models()),
    }
}

#[cfg(not(feature = "uzu"))]
pub(crate) async fn list_models() -> Result<Vec<ModelInfo>, String> {
    Err(unavailable())
}

#[cfg(any(feature = "uzu", test))]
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

    #[cfg(all(feature = "uzu", target_os = "macos", target_arch = "aarch64"))]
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
