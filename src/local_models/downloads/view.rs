//! The same transfer measurements in the sidebar and the narrow-terminal panel.
use super::{Active, Downloads, Finished, State, percentage};
use roomkit_tui::protocol::{
    BackgroundStatus, Choice, Event, ModelLibraryEntry, PanelSpec, SidebarAction, SidebarContent,
    SidebarEntry, SidebarSection, SidebarTone,
};

impl Downloads {
    fn entries<'a>(state: &State, recent: impl Iterator<Item = &'a Finished>) -> Vec<SidebarEntry> {
        let mut rows: Vec<_> = state.active.values().take(16).map(active_entry).collect();
        if state.active.len() > rows.len() {
            rows.push(SidebarEntry::new(format!(
                "{} more active downloads",
                state.active.len() - rows.len()
            )));
        }
        for job in recent {
            let (detail, tone) = match &job.outcome {
                Ok(()) => ("Downloaded and ready to select", SidebarTone::Success),
                Err(error) => (error.as_str(), SidebarTone::Error),
            };
            rows.push(
                SidebarEntry::new(&job.name)
                    .with_detail(detail)
                    .with_tone(tone),
            );
        }
        rows
    }

    /// Expose progress beside the composer when its background shortcut is free.
    pub fn show_progress(&self, events: &mut [Event]) {
        let state = crate::sync::lock(&self.state);
        let Some(job) = state.active.values().next() else {
            return;
        };
        let label = job.bytes.map_or_else(
            || format!("{}: preparing", job.source),
            |(done, total)| {
                let pct = percentage(done, total);
                format!("{} {} {pct}%", job.source, bar(pct))
            },
        );
        for event in events {
            if let Event::BackgroundChanged { status, .. } = event
                && status.is_none()
            {
                *status = Some(BackgroundStatus::new(&label, "downloads", ""));
            }
        }
    }

    pub fn sidebar(&self) -> Option<SidebarSection> {
        let state = crate::sync::lock(&self.state);
        let mut entries = Self::entries(&state, state.recent.iter().filter(|job| !job.dismissed));
        if entries.is_empty() {
            return None;
        }
        let action = if state.active.is_empty() {
            let ticket = state.completed_batch()?;
            for entry in &mut entries {
                entry.action = Some(SidebarAction::new("downloads", ""));
            }
            SidebarAction::new("downloads", format!("dismiss {ticket}"))
        } else {
            SidebarAction::new("downloads", "")
        };
        Some(
            SidebarSection::new("Model downloads", SidebarContent::Entries { entries })
                .with_action(action),
        )
    }

    pub fn panel(&self) -> PanelSpec {
        let state = crate::sync::lock(&self.state);
        let rows: Vec<_> = Self::entries(&state, state.recent.iter())
            .into_iter()
            .map(|entry| format!("{}\n{}", entry.label, entry.detail))
            .collect();
        let mut spec = PanelSpec::new("local-model-downloads", "downloads", "Model downloads", "")
            .with_dismiss("close");
        // Keep destructive actions off the first row as transfers finish or the view opens.
        let mut actions = vec![
            Choice::new("marketplace", "Model library").with_model_library(ModelLibraryEntry::Back),
        ];
        if rows.is_empty() {
            return spec.with_actions(actions).with_empty_state("No model downloads", "Choose a model in the model library and start a download. Its progress will appear here.");
        }
        spec.body = if state.active.is_empty() {
            rows.join("\n\n")
        } else {
            format!(
                "Press Esc to keep chatting while downloads continue.\n\n{}",
                rows.join("\n\n")
            )
        };
        for job in state.active.values().take(16) {
            actions.push(Choice::new(
                format!("cancel {}", job.ticket),
                format!("Cancel {}", short_name(&job.name)),
            ));
        }
        for job in &state.recent {
            if job.outcome.is_ok() {
                actions.push(Choice::new(
                    format!("use {}", job.id),
                    format!("Use {}", short_name(&job.name)),
                ));
            }
        }
        spec.with_actions(actions)
    }
}

fn short_name(name: &str) -> String {
    name.chars().take(60).collect()
}

fn active_entry(job: &Active) -> SidebarEntry {
    let detail = job.bytes.map_or_else(
        || "Preparing download".into(),
        |(done, total)| {
            let percent = percentage(done, total);
            let stage = if done == total { " · verifying" } else { "" };
            format!(
                "{} {percent}% · {} / {}{stage}",
                bar(percent),
                size(done),
                size(total)
            )
        },
    );
    SidebarEntry::new(&job.name).with_detail(detail)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B"),
        1000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

fn bar(percent: u64) -> String {
    let filled = (percent / 10) as usize;
    format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled))
}
