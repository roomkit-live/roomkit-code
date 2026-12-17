//! Apply project recall to the request the engine actually sends, including every tool round.
use super::View;
use crate::providers::CodeProvider;
use roomkit_ai::{
    AiContext, AiProvider, AiResponse, ModelInfo, ProviderError, ProviderStream, TextStream,
};
use std::{
    borrow::Cow,
    future::poll_fn,
    sync::{Arc, OnceLock},
};

#[derive(Clone)]
pub(crate) struct AgentProvider {
    inner: CodeProvider,
    view: Option<View>,
    tool_snapshot: Option<Arc<str>>,
    reread_bytes: Arc<OnceLock<usize>>,
}
impl AgentProvider {
    pub fn new(inner: CodeProvider, view: Option<View>, tool_snapshot: String) -> Self {
        Self {
            inner,
            view,
            tool_snapshot: Some(tool_snapshot.into()),
            reread_bytes: Arc::default(),
        }
    }
    pub(crate) fn text_chat(inner: CodeProvider) -> Self {
        Self {
            inner,
            view: None,
            tool_snapshot: None,
            reread_bytes: Arc::default(),
        }
    }
    pub(crate) fn is_text_chat(&self) -> bool {
        self.tool_snapshot.is_none()
    }

    pub(crate) fn tool_snapshot(&self) -> Option<&str> {
        self.tool_snapshot.as_deref()
    }

    /// This engine-owned schema is available only once a turn declares it.
    pub(crate) fn reread_bytes(&self) -> usize {
        self.reread_bytes.get().copied().unwrap_or_default()
    }

    async fn request<'a>(&self, ctx: &'a AiContext) -> Cow<'a, AiContext> {
        if self.is_text_chat() {
            return Cow::Owned(crate::providers::uzu::text_request(ctx));
        }
        if self.reread_bytes.get().is_none()
            && let Some(tool) = ctx
                .tools
                .iter()
                .find(|tool| tool.name == crate::names::READ_STORED_RESULT)
        {
            self.reread_bytes.get_or_init(|| {
                roomkit_ai::chat_tool_declarations(std::slice::from_ref(tool))
                    .iter()
                    .map(|schema| schema.to_string().len())
                    .sum()
            });
        }
        let mut request = match &self.view {
            Some(v) => v.prepare(ctx).await,
            None => Cow::Borrowed(ctx),
        };
        crate::files::refresh_observations(&mut request);
        request
    }
}
impl AiProvider for AgentProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn model_name(&self) -> &str {
        self.inner.model_name()
    }
    fn catalog_entry(&self) -> Option<ModelInfo> {
        self.inner.catalog_entry()
    }
    fn supports_vision(&self) -> bool {
        self.inner.supports_vision()
    }
    fn max_tools(&self) -> Option<usize> {
        self.inner.max_tools()
    }
    fn supports_deferred_tools(&self) -> bool {
        self.inner.supports_deferred_tools()
    }
    fn supports_streaming(&self) -> bool {
        self.inner.supports_streaming()
    }
    fn supports_structured_streaming(&self) -> bool {
        self.inner.supports_structured_streaming()
    }
    fn supports_response_schema(&self) -> bool {
        self.inner.supports_response_schema()
    }
    fn supports_response_schema_with_tools(&self) -> bool {
        self.inner.supports_response_schema_with_tools()
    }
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.inner.list_models().await
    }
    async fn generate(&self, ctx: &AiContext) -> Result<AiResponse, ProviderError> {
        self.inner.generate(self.request(ctx).await.as_ref()).await
    }
    fn generate_stream<'a>(&'a self, ctx: &'a AiContext) -> TextStream<'a> {
        Box::pin(async_stream::stream! {
            let request=self.request(ctx).await;
            let mut stream=self.inner.generate_stream(&request);
            while let Some(item)=poll_fn(|cx|stream.as_mut().poll_next(cx)).await {yield item;}
        })
    }
    fn generate_structured_stream<'a>(&'a self, ctx: &'a AiContext) -> ProviderStream<'a> {
        Box::pin(async_stream::stream! {
            let request=self.request(ctx).await;
            let mut stream=self.inner.generate_structured_stream(&request);
            while let Some(item)=poll_fn(|cx|stream.as_mut().poll_next(cx)).await {yield item;}
        })
    }
    async fn close(&self) {
        self.inner.close().await;
    }
}

#[cfg(all(
    test,
    any(all(target_os = "macos", target_arch = "aarch64"), target_os = "linux")
))]
mod tests {
    use super::*;
    use roomkit_ai::{AiMessage, AiRole, AiTool};

    #[tokio::test]
    async fn uzu_coding_channels_forward_tool_rounds_and_chat_channels_filter_them()
    -> crate::Result<()> {
        let models = crate::providers::uzu::Models::default();
        let Ok(inner) = models.provider(&crate::providers::uzu::default_model(), None, None) else {
            return Ok(());
        };
        let coding = AgentProvider::new(inner.clone(), None, String::new());
        let chat = AgentProvider::text_chat(inner);
        let ctx = AiContext {
            tools: vec![AiTool::new("read", "Read a file")?],
            messages: vec![AiMessage::new(AiRole::Tool, "private ticket code")],
            ..Default::default()
        };
        assert!(coding.supports_response_schema());
        assert!(!coding.supports_response_schema_with_tools());
        assert!(matches!(coding.request(&ctx).await, Cow::Borrowed(_)));
        let filtered = chat.request(&ctx).await;
        assert!(filtered.tools.is_empty());
        assert!(filtered.messages.is_empty());
        Ok(())
    }
}
