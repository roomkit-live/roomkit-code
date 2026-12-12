//! Application provider selection, shared by launch settings and saved profiles.
use roomkit_ai::{
    AiContext, AiProvider, AiResponse, ModelInfo, ProviderError, ProviderStream, TextStream,
};
mod anthropic;
mod kind;
pub(crate) mod uzu;
pub(crate) use anthropic::Anthropic;
pub(crate) use kind::ProviderKind;
use roomkit_providers_anthropic::Anthropic as AnthropicAiProvider;
use roomkit_providers_gemini::Gemini;
use roomkit_providers_openai::{OpenAi as OpenAiAiProvider, OpenRouter};

#[cfg(test)]
mod openai_tests;

/// The same channel and compaction code serve every provider.
#[derive(Clone)]
pub(crate) enum CodeProvider {
    OpenAi(OpenAiAiProvider),
    Gemini { provider: Gemini, vision: bool },
    OpenRouter { provider: OpenRouter, vision: bool },
    Local(crate::local_models::Local),
    Uzu(std::sync::Arc<uzu::Model>),
    Anthropic { provider: Anthropic, vision: bool },
}

// AiProvider has async methods. Dispatch to the concrete SDK client once here;
// the methods below override routing only for Code-specific behavior.
macro_rules! native_call {
    ($provider:expr, $method:ident($($arg:expr),*) $(.$await:ident)?) => {
        match $provider {
            Self::OpenAi(p) => p.$method($($arg),*) $(.$await)?,
            Self::Gemini { provider: p, .. } => p.$method($($arg),*) $(.$await)?,
            Self::OpenRouter { provider: p, .. } => p.$method($($arg),*) $(.$await)?,
            Self::Anthropic { provider: p, .. } => p.inner.$method($($arg),*) $(.$await)?,
            Self::Local(p) => p.inner.$method($($arg),*) $(.$await)?,
            Self::Uzu(p) => p.native.$method($($arg),*) $(.$await)?,
        }
    };
}

impl AiProvider for CodeProvider {
    fn name(&self) -> &str {
        native_call!(self, name())
    }

    fn model_name(&self) -> &str {
        match self {
            Self::Local(p) => &p.model,
            _ => native_call!(self, model_name()),
        }
    }

    fn catalog_entry(&self) -> Option<ModelInfo> {
        native_call!(self, catalog_entry())
    }

    fn supports_vision(&self) -> bool {
        match self {
            Self::Gemini { vision, .. } | Self::Anthropic { vision, .. } => *vision,
            Self::OpenRouter { provider, vision } => *vision && provider.supports_vision(),
            Self::Uzu(p) => p.supports_vision(),
            Self::Local(p) => p.supports_vision(),
            _ => native_call!(self, supports_vision()),
        }
    }

    fn max_tools(&self) -> Option<usize> {
        native_call!(self, max_tools())
    }

    fn supports_deferred_tools(&self) -> bool {
        native_call!(self, supports_deferred_tools())
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn supports_structured_streaming(&self) -> bool {
        true
    }

    fn supports_response_schema(&self) -> bool {
        native_call!(self, supports_response_schema())
    }

    fn supports_response_schema_with_tools(&self) -> bool {
        native_call!(self, supports_response_schema_with_tools())
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        match self {
            Self::Local(p) => p.list_models().await,
            _ => native_call!(self, list_models().await),
        }
    }

    async fn generate(&self, context: &AiContext) -> Result<AiResponse, ProviderError> {
        match self {
            Self::Local(p) => p.generate(context).await,
            Self::Uzu(p) => roomkit_providers_client::stream::whole(p.events(context)).await,
            Self::Anthropic { provider: p, .. } => p.generate(context).await,
            _ => native_call!(self, generate(context).await),
        }
    }

    fn generate_stream<'a>(&'a self, context: &'a AiContext) -> TextStream<'a> {
        match self {
            Self::Local(p) => p.generate_stream(context),
            Self::Uzu(p) => roomkit_providers_client::stream::text(p.events(context)),
            Self::Anthropic { provider: p, .. } => p.generate_stream(context),
            _ => native_call!(self, generate_stream(context)),
        }
    }

    fn generate_structured_stream<'a>(&'a self, context: &'a AiContext) -> ProviderStream<'a> {
        match self {
            Self::Local(p) => p.generate_structured_stream(context),
            Self::Uzu(p) => p.events(context),
            Self::Anthropic { provider: p, .. } => p.generate_structured_stream(context),
            _ => native_call!(self, generate_structured_stream(context)),
        }
    }
}
