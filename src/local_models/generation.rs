//! Optional sampling and template settings for one agent's GGUF.
use roomkit_ai::{AiContext, AiProvider};
use roomkit_providers_llamacpp::{LlamaCpp, LlamaCppConfig};
use roomkit_providers_openai::{OpenAi, OpenAiConfig};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Generation {
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u32>,
    pub min_p: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub repetition_penalty: Option<f64>,
    pub reasoning_effort: Option<String>,
    pub enable_thinking: Option<bool>,
    pub preserve_thinking: Option<bool>,
}

impl Generation {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self
            .temperature
            .is_some_and(|v| !(0.0..=f64::from(f32::MAX)).contains(&v))
        {
            return Err("Temperature must be a finite, nonnegative number".into());
        }
        for (name, value) in [("Top P", self.top_p), ("Min P", self.min_p)] {
            if value.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
                return Err(format!("{name} must be between 0 and 1"));
            }
        }
        if self.top_k.is_some_and(|v| v > i32::MAX as u32) {
            return Err("Top K exceeds the llama.cpp integer limit".into());
        }
        if self
            .presence_penalty
            .is_some_and(|v| !(v as f32).is_finite())
        {
            return Err("Presence penalty must be finite".into());
        }
        if self
            .repetition_penalty
            .is_some_and(|v| !(v as f32).is_finite() || v as f32 <= 0.0)
        {
            return Err("Repetition penalty must be finite and positive".into());
        }
        if let Some(effort) = self.reasoning_effort.as_deref() {
            if !crate::profiles::model::LLAMA_EFFORTS.contains(&effort) {
                return Err("Choose a supported llama.cpp reasoning effort".into());
            }
            if self.enable_thinking == Some(effort == "off") {
                return Err(
                    "Thinking and reasoning effort disagree. Set one to model default.".into(),
                );
            }
        }
        Ok(())
    }

    // llama-server merges its template defaults with each request's thinking controls.
    pub(super) fn configure_server(&self, config: &mut LlamaCppConfig) {
        if let Some(preserve) = self.preserve_thinking {
            config.extra_args.extend([
                "--chat-template-kwargs".into(),
                serde_json::json!({"preserve_thinking": preserve}).to_string(),
            ]);
        }
    }

    // Use the same loopback-only chat client as LlamaCpp, with per-agent request
    // parameters. Agents with different samplers can share the loaded weights.
    pub(super) fn wire(
        &self,
        server: &LlamaCpp,
        max_tokens: u32,
        timeout: std::time::Duration,
    ) -> Result<OpenAi, String> {
        let mut body = roomkit::model::Metadata::new();
        for (name, value) in [
            ("temperature", self.temperature),
            ("top_p", self.top_p),
            ("min_p", self.min_p),
            ("presence_penalty", self.presence_penalty),
            ("repeat_penalty", self.repetition_penalty),
        ] {
            if let Some(value) = value {
                body.insert(name.into(), value.into());
            }
        }
        if let Some(value) = self.top_k {
            body.insert("top_k".into(), value.into());
        }
        let config = OpenAiConfig {
            max_tokens: Some(max_tokens),
            timeout,
            supports_custom_temperature: Some(false),
            extra_body: Some(body),
            // The template decides which prior reasoning to retain. It needs
            // the assistant's reasoning_content to make that decision.
            thinking_field: self.preserve_thinking.map(|_| "reasoning_content".into()),
            ..OpenAiConfig::new("none", server.model_name())
        };
        let port = url::Url::parse(&server.base_url())
            .ok()
            .and_then(|u| u.port())
            .ok_or("Missing managed llama.cpp port")?;
        OpenAi::for_llamacpp(config, port, None).map_err(|e| e.to_string())
    }

    pub(super) fn request<'a>(&self, input: &'a AiContext) -> Cow<'a, AiContext> {
        let mut request = Cow::Borrowed(input);
        // A turn can override the GGUF defaults, e.g. titles ask for no reasoning.
        // Qwen rejects a positive effort alongside enable_thinking=false.
        let disabled = input.thinking_budget == Some(0) || input.enable_thinking == Some(false);
        // /effort off also works on templates which reject the literal level.
        let switch_off = input.reasoning_effort.as_deref() == Some("off");
        let thinking_requested =
            input.enable_thinking == Some(true) || input.thinking_budget.is_some_and(|n| n > 0);
        let model_effort = self
            .reasoning_effort
            .as_deref()
            .filter(|e| *e != "off" || !thinking_requested);
        let effort = if switch_off || disabled {
            None
        } else {
            input.reasoning_effort.as_deref().or(model_effort)
        };
        let turn_off = switch_off || effort == Some("off");
        let effort = effort.filter(|level| *level != "off");
        let enabled = if turn_off {
            Some(false)
        } else if input.reasoning_effort.is_some() || input.thinking_budget.is_some() {
            input.enable_thinking
        } else {
            input.enable_thinking.or(self.enable_thinking)
        };
        if effort != input.reasoning_effort.as_deref() {
            request.to_mut().reasoning_effort = effort.map(str::to_owned);
        }
        if enabled != input.enable_thinking {
            request.to_mut().enable_thinking = enabled;
        }
        if enabled == Some(false) && input.thinking_budget.is_some_and(|n| n > 0) {
            request.to_mut().thinking_budget = Some(0);
        }
        request
    }
}

#[cfg(test)]
mod tests;
