//! A provider can echo credentials or conversation text in an error body.
//! Only display known causes and the numeric WebSocket handshake status.
use super::audio::Heard;
use roomkit::voice::VoiceSessionState;
use roomkit_realtime::RealtimeVoiceProvider;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub(super) fn observe(
    provider: &dyn RealtimeVoiceProvider,
    failed: CancellationToken,
    events: mpsc::Sender<Heard>,
) -> watch::Receiver<Option<String>> {
    let (report, reason) = watch::channel(None);
    provider.on_error(Arc::new(move |session, code, message| {
        let message = describe(&code, &message);
        if session.state() != VoiceSessionState::Ended {
            // A rejected operation can be reported while the socket keeps serving audio.
            let _ = events.try_send(Heard::Warning(message));
            return;
        }
        report.send_if_modified(|first| {
            if first.is_some() {
                return false;
            }
            *first = Some(message);
            true
        });
        failed.cancel();
    }));
    reason
}

pub(super) fn describe(code: &str, detail: &str) -> String {
    if code == "input_captions_unavailable" {
        return "Live microphone captions are unavailable for this call. You can keep talking. Check Gemini Transcribe access and quota for this API key.".into();
    }
    let message = detail.to_ascii_lowercase();
    if let Some(status) = message
        .strip_prefix("openai websocket handshake refused (")
        .or_else(|| message.strip_prefix("gemini live websocket handshake refused ("))
        .and_then(|s| s.split([' ', ')']).next())
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|s| (100..600).contains(s))
    {
        let action = match status {
            401 => "Check the API key of the selected connection in /providers.",
            403 => "Check this API project's access to the selected realtime model.",
            404 | 405 | 426 => {
                "Check that the connection's API base serves the selected realtime model in /providers."
            }
            429 => "Check the API project's quota and rate limits.",
            _ => "Check the realtime endpoint of the selected connection in /providers.",
        };
        return format!("Voice connection refused (HTTP {status}). {action}");
    }
    if !code.is_empty()
        || message.starts_with("gpt-live")
        || message.starts_with("gemini live")
        || message.contains("api key not valid")
        || message.starts_with("provider connection failed")
    {
        return provider_report(code, &message);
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

// The adapter returns a formatted service error during session.start, but passes
// the same code separately through on_error afterwards. Decode both forms.
fn provider_report(callback_code: &str, detail: &str) -> String {
    let (code, message) = if !callback_code.is_empty() {
        (callback_code, detail)
    } else if let Some(error) = detail.strip_prefix("gpt-live session failed to start: ") {
        error.split_once(": ").unwrap_or(("", error))
    } else if let Some(error) = detail.strip_prefix("provider connection failed [") {
        error.split_once("]: ").unwrap_or(("", error))
    } else {
        ("", detail)
    };
    let reason = provider_reason(code, message);
    // A compatible endpoint controls both code and param. Only include known
    // protocol literals; messages may contain keys, prompts or transcripts.
    let code = match code {
        "invalid_api_key"
        | "invalid_request_error"
        | "invalid_request"
        | "invalid_value"
        | "unsupported_value"
        | "unknown_parameter"
        | "missing_required_parameter"
        | "bad_model"
        | "invalid_model"
        | "model_not_found"
        | "unsupported_model"
        | "invalid_voice"
        | "unsupported_voice"
        | "permission_denied"
        | "insufficient_permissions"
        | "insufficient_quota"
        | "credit_balance_exhausted"
        | "billing_not_active"
        | "rate_limit_exceeded"
        | "session_expired"
        | "server_error"
        | "connection_closed"
        | "authentication_error" => Some(code),
        _ => None,
    };
    let field = message
        .rsplit_once(" (param: ")
        .and_then(|(_, p)| p.strip_suffix(')'));
    let field = match field {
        Some(
            p @ ("session"
            | "session.model"
            | "model"
            | "session.audio"
            | "session.audio.format"
            | "session.audio.format.rate"
            | "session.audio.output"
            | "session.audio.output.voice"
            | "audio.output.voice"
            | "voice"
            | "session.delegation"
            | "session.delegation.type"
            | "session.instructions"
            | "session.input"),
        ) => Some(p),
        _ => None,
    };
    match (code, field) {
        (Some(code), Some(field)) => format!("{reason} [{code} · {field}]"),
        (Some(code), None) => format!("{reason} [{code}]"),
        (None, Some(field)) => format!("{reason} [{field}]"),
        (None, None) => reason.to_owned(),
    }
}

fn provider_reason(code: &str, message: &str) -> &'static str {
    if matches!(code, "invalid_api_key" | "authentication_error")
        || message.contains("incorrect api key")
        || message.contains("api key not valid")
    {
        "The voice provider rejected the API key. Check the selected connection in /providers."
    } else if code == "credit_balance_exhausted" {
        "This API organization is out of credits. Add credits in its billing settings or choose a funded connection in /voice settings."
    } else if matches!(code, "insufficient_quota" | "rate_limit_exceeded")
        || message.contains("resource_exhausted")
        || message.contains("insufficient_quota")
        || message.contains("rate_limit_exceeded")
    {
        "The voice provider reported a quota or rate limit. Check this API project."
    } else if code == "billing_not_active" {
        "Billing is inactive for this API project. Check the billing settings of the selected connection."
    } else if matches!(
        code,
        "model_not_found" | "bad_model" | "invalid_model" | "unsupported_model"
    ) || message.contains("unknown model")
        || message.contains("(param: session.model)")
    {
        "The realtime model is unavailable for this connection. Choose another model in /voice settings."
    } else if matches!(code, "permission_denied" | "insufficient_permissions")
        || message.contains("permission")
        || message.contains("not authorized")
    {
        "The API project lacks permission for this realtime session. Check the selected connection in /providers."
    } else if matches!(code, "invalid_voice" | "unsupported_voice")
        || message.contains("invalid_voice")
        || message.contains("audio.output.voice")
        || message.contains("unsupported voice")
        || message.contains("(param: voice)")
    {
        "The provider rejected the voice selection. Choose another speaking voice in /voice settings."
    } else {
        match code {
            "session_expired" => "The voice session expired. Start a new call.",
            "server_error" => {
                "The realtime service reported an internal error. Try connecting again."
            }
            "connection_closed" => "The realtime provider closed the connection.",
            _ => "The realtime service returned an error for this configuration.",
        }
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
            (
                "",
                "Gemini Live WebSocket handshake refused (401 Unauthorized)",
                "HTTP 401",
            ),
            (
                "",
                "Gemini Live closed before setupComplete (API key not valid: private-token)",
                "API key",
            ),
            ("rate_limit_exceeded", "private-token", "quota"),
            (
                "",
                "GPT-Live session failed to start: credit_balance_exhausted: You have no credits remaining.",
                "out of credits",
            ),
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

    #[test]
    fn a_rejected_start_preserves_the_service_code_and_field_on_both_paths() {
        let body = "unknown value private-token (param: session.audio.output.voice)";
        let callback = describe("invalid_value", body);
        for envelope in [
            format!("GPT-Live session failed to start: invalid_value: {body}"),
            format!("Provider connection failed [invalid_value]: {body}"),
        ] {
            assert_eq!(describe("", &envelope), callback);
        }
        assert!(callback.contains("[invalid_value · session.audio.output.voice]"));
        assert!(!callback.contains("private-token"));
        let error = describe(
            "",
            "GPT-Live session failed to start: bad_model: unknown model",
        );
        assert!(error.contains("model is unavailable") && error.contains("[bad_model]"));
        let billing = describe("credit_balance_exhausted", "private-token");
        assert!(billing.contains("billing") && billing.contains("[credit_balance_exhausted]"));
        assert!(!billing.contains("private-token"));
        let unknown = describe("private-token", "arbitrary content (param: private-token)");
        assert!(!unknown.contains("private-token") && !unknown.contains("arbitrary content"));
    }
}
