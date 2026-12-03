//! A provider can echo credentials or conversation text in an error body.
//! Only display known causes and the numeric WebSocket handshake status.
use roomkit_realtime::RealtimeVoiceProvider;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub(super) fn observe(
    provider: &dyn RealtimeVoiceProvider,
    failed: CancellationToken,
) -> watch::Receiver<Option<String>> {
    let (report, reason) = watch::channel(None);
    provider.on_error(Arc::new(move |_, code, message| {
        report.send_if_modified(|first| {
            if first.is_some() {
                return false;
            }
            *first = Some(describe(&code, &message));
            true
        });
        failed.cancel();
    }));
    reason
}

pub(super) fn describe(code: &str, detail: &str) -> String {
    let message = detail.to_ascii_lowercase();
    if let Some(status) = message
        .strip_prefix("openai websocket handshake refused (")
        .and_then(|s| s.split([' ', ')']).next())
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|s| (100..600).contains(s))
    {
        let action = match status {
            401 => "Check the API key of the selected connection in /providers.",
            403 => "Check this API project's access to the selected realtime model.",
            404 | 405 | 426 => {
                "Check that the connection's API base serves GPT-Live in /providers."
            }
            429 => "Check the API project's quota and rate limits.",
            _ => "Check the realtime endpoint of the selected connection in /providers.",
        };
        return format!("Voice connection refused (HTTP {status}). {action}");
    }
    if !code.is_empty()
        || message.starts_with("gpt-live")
        || message.starts_with("provider connection failed")
    {
        return provider_reason(code, &message).to_owned();
    }
    let reason = if message.contains("tls handshake") {
        "Voice TLS connection failed. Check the endpoint and its certificate."
    } else if message.contains("websocket") {
        "Could not connect to the realtime WebSocket. Check the endpoint and network connection."
    } else if message.contains("permission") || message.contains("not authorized") {
        "Audio permission denied. Allow this terminal to use the microphone in system settings."
    } else if message.contains("audio device") && message.contains("not found")
        || message.contains("device is no longer available")
    {
        "The selected audio device is unavailable. Choose a connected device in /voice settings."
    } else if message.contains("no default microphone") || message.contains("no default speaker") {
        "No system default audio device is available. Choose a microphone and output in /voice settings."
    } else if message.contains("stream")
        || message.contains("sample rate")
        || message.contains("pcm configuration")
    {
        "Could not open the audio stream. Check the microphone and output in /voice settings."
    } else {
        "Voice session could not connect. Check the selected connection and audio devices in /voice settings."
    };
    reason.to_owned()
}

fn provider_reason(code: &str, message: &str) -> &'static str {
    if code == "invalid_api_key" || message.contains("invalid_api_key") {
        "The voice provider rejected the API key. Check the selected connection in /providers."
    } else if matches!(code, "insufficient_quota" | "rate_limit_exceeded")
        || message.contains("insufficient_quota")
        || message.contains("rate_limit_exceeded")
    {
        "The voice provider reported a quota or rate limit. Check this API project."
    } else if code == "model_not_found" || message.contains("model_not_found") {
        "The realtime model is unavailable for this connection. Choose another model in /voice settings."
    } else if message.contains("permission") || message.contains("not authorized") {
        "The API project lacks permission for this realtime session. Check the selected connection in /providers."
    } else if code == "invalid_voice"
        || message.contains("invalid_voice")
        || message.contains("audio.output.voice")
        || message.contains("unsupported voice")
    {
        "The provider rejected the voice selection. Choose another speaking voice in /voice settings."
    } else if code == "connection_closed" {
        "The realtime provider closed the connection."
    } else {
        "The realtime provider rejected the session. Check the selected model and connection in /voice settings."
    }
}

#[cfg(test)]
mod tests {
    use super::describe;
    #[test]
    fn provider_refusals_and_device_errors_have_distinct_safe_guidance() {
        for (code, detail, expected) in [
            (
                "",
                "OpenAI WebSocket handshake refused (403 Forbidden)",
                "HTTP 403",
            ),
            (
                "",
                "OpenAI WebSocket handshake refused (404 Not Found)",
                "HTTP 404",
            ),
            (
                "",
                "GPT-Live session failed to start: invalid_request: permission denied for private-token",
                "API project",
            ),
            (
                "",
                "GPT-Live session failed to start: invalid_value: session.audio.output.voice",
                "speaking voice",
            ),
            ("rate_limit_exceeded", "private-token", "quota"),
            (
                "",
                "audio device Name(private-token) was not found",
                "audio device",
            ),
            ("", "permission denied", "microphone"),
        ] {
            let report = describe(code, detail);
            assert!(report.contains(expected));
            assert!(!report.contains("private-token"));
        }
    }
}
