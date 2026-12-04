//! Connection settings shared by the CLI, saved profiles and provider picker.
use super::{AnthropicAiProvider, Gemini, ModelInfo, OpenAiAiProvider, OpenRouter, uzu};
use roomkit_ai::AiProvider;
use serde::{Deserialize, Serialize};

/// Wire protocol of a connection. Older profiles use OpenAI-compatible requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
#[value(rename_all = "lowercase")]
pub(crate) enum ProviderKind {
    #[default]
    OpenAi,
    #[serde(rename = "openai-api")]
    #[value(name = "openai-api")]
    OpenAiApi,
    Anthropic,
    Gemini,
    OpenRouter,
    LlamaCpp,
    Uzu,
}

pub(crate) struct ProviderInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub engine_name: &'static str,
    pub default_url: &'static str,
    pub key_env: &'static [&'static str],
}

impl ProviderKind {
    pub fn is_local(self) -> bool {
        matches!(self, Self::LlamaCpp | Self::Uzu)
    }

    pub fn info(self) -> ProviderInfo {
        const OPENAI_API: &str = "https://api.openai.com/v1";
        match self {
            Self::OpenAi => ProviderInfo {
                id: "openai",
                label: "OpenAI-compatible",
                help: "Chat Completions",
                engine_name: "OpenAIAIProvider",
                default_url: "",
                key_env: &["ROOMKIT_API_KEY"],
            },
            Self::OpenAiApi => ProviderInfo {
                id: "openai-api",
                label: "OpenAI API",
                help: OPENAI_API,
                engine_name: "OpenAIAIProvider",
                default_url: OPENAI_API,
                key_env: &["ROOMKIT_API_KEY"],
            },
            Self::Anthropic => ProviderInfo {
                id: "anthropic",
                label: "Anthropic",
                help: "Native Messages API",
                engine_name: "AnthropicAIProvider",
                default_url: "https://api.anthropic.com",
                key_env: &["ROOMKIT_API_KEY", "ANTHROPIC_API_KEY"],
            },
            Self::Gemini => ProviderInfo {
                id: "gemini",
                label: "Google Gemini",
                help: "Gemini Developer API",
                engine_name: "GeminiAIProvider",
                default_url: "https://generativelanguage.googleapis.com/v1beta",
                key_env: &["ROOMKIT_API_KEY", "GOOGLE_API_KEY", "GEMINI_API_KEY"],
            },
            Self::OpenRouter => ProviderInfo {
                id: "openrouter",
                label: "OpenRouter",
                help: "OpenRouter Chat Completions",
                engine_name: "OpenRouterAIProvider",
                default_url: "https://openrouter.ai/api/v1",
                key_env: &["ROOMKIT_API_KEY", "OPENROUTER_API_KEY"],
            },
            Self::LlamaCpp => ProviderInfo {
                id: "llamacpp",
                label: "Local llama.cpp",
                help: "Run a GGUF on this computer",
                engine_name: "llamacpp",
                default_url: "",
                key_env: &[],
            },
            Self::Uzu => ProviderInfo {
                id: "uzu",
                label: "Local Uzu",
                help: "Mirai models on Apple Silicon · no API key",
                engine_name: "uzu",
                default_url: "",
                key_env: &[],
            },
        }
    }

    /// The native Gemini client always sends requests to Google's Developer API.
    pub fn check_endpoint(self, base_url: &str) -> Result<(), String> {
        if self == Self::OpenAiApi && base_url.trim_end_matches('/') != self.info().default_url {
            return Err("OpenAI API uses https://api.openai.com/v1. Choose OpenAI-compatible for a custom URL.".into());
        }
        if self == Self::Gemini && base_url.trim_end_matches('/') != self.info().default_url {
            return Err(format!(
                "Gemini connections use the Developer API at {}",
                self.info().default_url
            ));
        }
        Ok(())
    }

    pub fn models(self) -> Vec<ModelInfo> {
        match self {
            Self::OpenAi | Self::OpenAiApi => OpenAiAiProvider::available_models(),
            Self::Anthropic => AnthropicAiProvider::available_models(),
            Self::Gemini => Gemini::available_models(),
            Self::OpenRouter => OpenRouter::available_models(),
            Self::LlamaCpp => Vec::new(),
            Self::Uzu => uzu::models(),
        }
    }
}
