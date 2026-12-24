//! A local provider prepares its optional fork on the first request.
use roomkit_ai::{
    AiContext, AiProvider, AiResponse, ModelInfo, ProviderError, ProviderErrorOptions,
    ProviderStream, TextStream,
};
use roomkit_providers_llamacpp::LlamaCpp;
use std::{future::poll_fn, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) struct Local {
    pub(super) report: super::observation::Reporter,
    pub(super) active: super::ActiveServer,
    pub(super) wire: Arc<roomkit_providers_openai::OpenAi>,
    pub(super) generation: super::Generation,
    pub(super) stop: tokio_util::sync::CancellationToken,
    pub(crate) model: String,
    pub(crate) inner: Arc<LlamaCpp>,
    pub(super) projector: Option<Arc<super::projector::Projector>>,
    pub(super) fork: Option<PathBuf>,
}

impl Local {
    pub(crate) fn supports_vision(&self) -> bool {
        self.projector.is_some()
    }

    async fn for_request(&self, context: &AiContext) -> Result<&Self, ProviderError> {
        use roomkit_ai::{AiContentPart, AiMessageContent, ToolResult, ToolResultPart};
        let Some(projector) = &self.projector else {
            return Ok(self);
        };
        if let Some(ready) = projector.prepared.get() {
            return Ok(ready);
        }
        let images = context.messages.iter().any(|message| {
            let AiMessageContent::Parts(parts) = &message.content else {
                return false;
            };
            parts.iter().any(|part| match part {
                AiContentPart::Image(_) => true,
                AiContentPart::ToolResult(tool) => match &tool.result {
                    ToolResult::Parts(parts) => {
                        parts.iter().any(|p| matches!(p, ToolResultPart::Image(_)))
                    }
                    ToolResult::Json(value) if value.is_array() => {
                        !tool.split_for_message().1.is_empty()
                    }
                    _ => false,
                },
                _ => false,
            })
        });
        if !images {
            return Ok(self);
        }
        projector.prepare(self).await.map_err(|e| {
            ProviderError::new(
                format!("Could not prepare the vision projector: {e}"),
                ProviderErrorOptions {
                    provider: "llamacpp".into(),
                    ..Default::default()
                },
            )
        })
    }

    async fn ready(&self) -> Result<(), ProviderError> {
        let model = self.inner.model_name();
        if super::hub::valid_repo(model.split(':').next().unwrap_or(model)) {
            return Err(ProviderError::new(
                "Select the installed GGUF in the model library",
                ProviderErrorOptions {
                    provider: "llamacpp".into(),
                    ..Default::default()
                },
            ));
        }
        if let Some(path) = &self.fork {
            tokio::select! {
                result=super::runtime::ensure(path)=>result,
                ()=self.stop.cancelled()=>Err("Local model preparation was cancelled".into()),
            }
            .map_err(|e| {
                ProviderError::new(
                    e,
                    ProviderErrorOptions {
                        provider: "llamacpp".into(),
                        ..Default::default()
                    },
                )
            })?;
        }
        Ok(())
    }

    // Requests to the same model can overlap. Switching waits for active readers before
    // releasing the previous child's weights and admitting the first request to the next.
    pub(super) async fn acquire(
        &self,
    ) -> Result<tokio::sync::OwnedRwLockReadGuard<Option<super::LoadedModel>>, ProviderError> {
        let shutdown = || {
            ProviderError::new(
                "Local inference is shutting down",
                ProviderErrorOptions {
                    provider: "llamacpp".into(),
                    ..Default::default()
                },
            )
        };
        if self.stop.is_cancelled() {
            return Err(shutdown());
        }
        self.ready().await?;
        let read = self.active.clone().read_owned().await;
        if self.stop.is_cancelled() {
            return Err(shutdown());
        }
        if read
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.server, &self.inner))
        {
            return Ok(read);
        }
        drop(read);
        let mut active = self.active.clone().write_owned().await;
        if self.stop.is_cancelled() {
            return Err(shutdown());
        }
        if !active
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.server, &self.inner))
        {
            let model = self.inner.model_name();
            let weights = if model.ends_with(".gguf") {
                Some(
                    std::fs::File::open(model)
                        .and_then(crate::storage::FileLease::shared)
                        .map_err(|e| {
                            ProviderError::new(
                                format!("Cannot reserve local GGUF weights: {e}"),
                                ProviderErrorOptions {
                                    provider: "llamacpp".into(),
                                    ..Default::default()
                                },
                            )
                        })?,
                )
            } else {
                None
            };
            if let Some(previous) = active.take() {
                previous.server.close().await;
            }
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return Err(shutdown()),
                result = self.inner.start() => result?,
            }
            *active = Some(super::LoadedModel {
                server: self.inner.clone(),
                _weights: weights,
            });
        }
        Ok(active.downgrade())
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let _server = self.acquire().await?;
        self.inner.list_models().await
    }

    pub async fn generate(&self, context: &AiContext) -> Result<AiResponse, ProviderError> {
        let local = self.for_request(context).await?;
        let _server = local.acquire().await?;
        local.inner.start().await?;
        let request = local.generation.request(context);
        let response = local.wire.generate(&request).await?;
        local.report.whole(&request, &response);
        Ok(response)
    }

    pub fn generate_structured_stream<'a>(&'a self, context: &'a AiContext) -> ProviderStream<'a> {
        Box::pin(async_stream::try_stream! {
            let local = self.for_request(context).await?;
            let _server = local.acquire().await?;
            local.inner.start().await?;
            let request = local.generation.request(context);
            let mut stream = local.wire.generate_structured_stream(&request);
            let mut observed = super::observation::Output::default();
            while let Some(part) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
                let event = part?;
                local.report.event(&request, &mut observed, &event);
                yield event;
            }
        })
    }

    pub fn generate_stream<'a>(&'a self, context: &'a AiContext) -> TextStream<'a> {
        Box::pin(async_stream::try_stream! {
            let mut stream = self.generate_structured_stream(context);
            while let Some(part) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
                if let roomkit_ai::StreamEvent::TextDelta(delta) = part? {
                    yield delta.text;
                }
            }
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture failures should stop the test")]
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn switching_gguf_waits_for_requests_and_releases_the_old_server() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("fixture-server");
        std::fs::write(
            &binary,
            r#"#!/usr/bin/env python3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class Health(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), Health).serve_forever()
"#,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let weights = dir.path().join("fixture.gguf");
        std::fs::write(&weights, b"fixture").unwrap();
        let mut cfg = roomkit_providers_llamacpp::LlamaCppConfig::new(weights.to_str().unwrap());
        cfg.binary = Some(binary);
        let server = Arc::new(LlamaCpp::new(cfg.clone()).unwrap());
        let generation = super::super::Generation::default();
        let first = Local {
            report: super::super::observation::Reporter::new(
                crate::diagnostics::Diagnostics::open(dir.path().join("diagnostics.jsonl"), false)
                    .unwrap(),
                "local",
                cfg.context_size,
                cfg.max_tokens,
            ),
            active: Default::default(),
            wire: Arc::new(
                generation
                    .wire(&server, cfg.max_tokens, cfg.timeout)
                    .unwrap(),
            ),
            generation,
            model: cfg.model.clone(),
            inner: server,
            fork: None,
            projector: None,
            stop: Default::default(),
        };
        let second = Local {
            inner: Arc::new(LlamaCpp::new(cfg).unwrap()),
            ..first.clone()
        };
        let in_flight = first.acquire().await.unwrap();
        first.inner.start().await.unwrap();
        let url = url::Url::parse(&first.inner.base_url()).unwrap();
        let address = ("127.0.0.1", url.port().unwrap());
        assert!(tokio::net::TcpStream::connect(address).await.is_ok());
        assert!(
            timeout(Duration::from_millis(40), second.acquire())
                .await
                .is_err()
        );
        drop(in_flight);
        let _next = second.acquire().await.unwrap();
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
    }
}
