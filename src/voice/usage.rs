//! Per-call voice metering, independent of coding turns and delegated tasks.
use super::{Kit, provider::Adapter};
use roomkit::{
    ConversationStore,
    model::{Metadata, RoomId},
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) const KEY: &str = "roomkit_code:voice_usage:v1";

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub(super) struct Report {
    provider: String,
    model: String,
    connected_ms: u64,
    closed: bool,
    live_seconds: Option<f64>,
    tokens: Option<(u64, u64)>,
    // Price at the time of the call, only for a known endpoint and tariff.
    micros_per_minute: Option<u64>,
}

#[derive(Default)]
pub(super) struct Meter {
    started: Option<Instant>,
    pub(super) report: Report,
}

impl Meter {
    pub(super) fn new(adapter: Adapter, model: &str) -> Self {
        Self {
            report: Report {
                provider: adapter.label().into(),
                model: model.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub(super) fn price(&mut self, base_url: &str) {
        // https://developers.openai.com/api/docs/models/gpt-live-1.1
        // This adapter uses an active WebSocket connection, without WebRTC standby.
        if base_url.trim_end_matches('/') == "https://api.openai.com/v1"
            && self.report.provider == Adapter::GptLive.label()
            && matches!(self.report.model.as_str(), "gpt-live-1" | "gpt-live-1.1")
        {
            self.report.micros_per_minute = Some(50_000);
        }
    }
    pub(super) fn start(&mut self) {
        self.started = Some(Instant::now());
    }
    pub(super) fn stop(&mut self) {
        self.report.connected_ms = self.millis();
        self.report.closed = true;
    }
    fn millis(&self) -> u64 {
        self.started.map_or(0, |at| {
            u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX)
        })
    }
    pub(super) fn observe(&mut self, adapter: Adapter, data: &Metadata) {
        if adapter == Adapter::GptLive {
            if let Some(seconds) = data
                .get("live_seconds")
                .and_then(|v| v.as_f64())
                .filter(|s| s.is_finite() && *s >= 0.0)
            {
                // OpenAI repeats cumulative call seconds on updates and on close.
                self.report.live_seconds =
                    Some(self.report.live_seconds.unwrap_or(0.0).max(seconds));
            }
        } else if let (Some(input), Some(output)) = (
            data.get("input_tokens").and_then(|v| v.as_u64()),
            data.get("output_tokens").and_then(|v| v.as_u64()),
        ) {
            let (i, o) = self.report.tokens.get_or_insert((0, 0));
            *i = i.saturating_add(input);
            *o = o.saturating_add(output);
        }
    }
    pub(super) fn snapshot(&self) -> Option<Report> {
        self.started?;
        let mut report = self.report.clone();
        if !report.closed {
            report.connected_ms = self.millis();
        }
        Some(report)
    }
}

pub(super) fn listen(
    adapter: Adapter,
    provider: &dyn roomkit_realtime::RealtimeVoiceProvider,
    events: tokio::sync::mpsc::Sender<super::audio::Heard>,
) -> Arc<Mutex<Meter>> {
    let meter = Arc::new(Mutex::new(Meter::new(adapter, provider.model_name())));
    let reports = meter.clone();
    provider.on_usage(Arc::new(move |_, data| {
        crate::sync::lock(&reports).observe(adapter, &data);
        let events = events.clone();
        Box::pin(async move {
            let _ = events.send(super::audio::Heard::Usage).await;
            Ok(())
        })
    }));
    meter
}

pub(super) async fn save(kit: &Kit, room: &str, call: Uuid, report: Report) -> crate::Result<()> {
    let room = RoomId::new(room)?;
    // Interactive sessions have one writer. Replace this call's checkpoint on
    // each usage update and again after draining the provider on disconnect.
    let mut calls = kit
        .store()
        .get_private_state(&room, KEY)
        .await?
        .unwrap_or_default();
    calls.insert(call.to_string(), serde_json::to_value(report)?);
    kit.store()
        .set_private_state(&room, KEY, Some(calls))
        .await?;
    Ok(())
}

impl Report {
    fn line(&self) -> String {
        let reported = self
            .live_seconds
            .and_then(|s| Duration::try_from_secs_f64(s).ok());
        let duration = reported.unwrap_or_else(|| Duration::from_millis(self.connected_ms));
        let source = if reported.is_some() {
            "reported"
        } else {
            "connected, local clock"
        };
        let mut line = format!(
            "Voice usage: {} ({}) · {} ({source})",
            self.provider,
            self.model,
            crate::exit_summary::elapsed(duration)
        );
        if let Some((input, output)) = self.tokens {
            line.push_str(&format!(" · input={input} output={output}"));
        }
        if let Some(rate) = self.micros_per_minute {
            let micros = u64::try_from(
                duration
                    .as_millis()
                    .saturating_mul(u128::from(rate))
                    .saturating_add(30_000)
                    / 60_000,
            )
            .unwrap_or(u64::MAX);
            let cost = roomkit_tui::protocol::ConversationCost::new(micros, "USD", true);
            line.push_str(&format!(" · cost {}", crate::exit_summary::amount(&cost)));
        } else {
            line.push_str(" · cost unavailable");
        }
        if !self.closed {
            line.push_str(" (partial)");
        }
        line
    }
}

pub(crate) async fn lines(kit: &Kit, room: &RoomId) -> crate::Result<Vec<String>> {
    let mut lines = Vec::new();
    if let Some(calls) = kit.store().get_private_state(room, KEY).await? {
        for value in calls.into_values() {
            lines.push(serde_json::from_value::<Report>(value)?.line());
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_openai_seconds_are_cumulative_and_priced_only_at_the_official_endpoint() {
        let mut meter = Meter::new(Adapter::GptLive, "gpt-live-1.1");
        meter.start();
        for seconds in [20, 60, 60] {
            meter.observe(
                Adapter::GptLive,
                &[("live_seconds".into(), seconds.into())]
                    .into_iter()
                    .collect(),
            );
        }
        meter.stop();
        meter.price("https://proxy.example/v1");
        assert!(meter.report.line().ends_with("cost unavailable"));
        meter.price("https://api.openai.com/v1");
        assert!(
            meter
                .report
                .line()
                .ends_with("1m 00s (reported) · cost ≈ $0.05")
        );
    }

    #[test]
    fn gemini_reports_tokens_even_when_their_modalities_and_price_are_unknown() {
        let mut meter = Meter::new(Adapter::GeminiLive, "gemini-4-live");
        meter.start();
        for (input, output) in [(5, 10), (17, 8)] {
            meter.observe(
                Adapter::GeminiLive,
                &[
                    ("input_tokens".into(), input.into()),
                    ("output_tokens".into(), output.into()),
                ]
                .into_iter()
                .collect(),
            );
        }
        assert!(
            meter
                .report
                .line()
                .contains("input=22 output=18 · cost unavailable (partial)")
        );
    }
}
