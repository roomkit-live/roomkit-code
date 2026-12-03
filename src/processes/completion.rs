//! Surface tool-owned background job endings in the attached conversation.
use futures_core::Stream;
use roomkit::model::ChannelId;
use roomkit_tools_process::{JobEnd, JobEnds, JobTool, ProcessEnd};
use roomkit_tui::protocol::{Event, Item, Message};
use roomkit_tui_engine::SessionConfig;
use std::{collections::VecDeque, future::poll_fn};

pub(super) struct Completions {
    processes: JobEnds,
    shells: JobEnds,
    processes_closed: bool,
    shells_closed: bool,
    recent: VecDeque<Event>,
}

impl Completions {
    pub(super) fn new(processes: JobEnds, shells: JobEnds) -> Self {
        Self {
            processes,
            shells,
            processes_closed: false,
            shells_closed: false,
            recent: VecDeque::new(),
        }
    }

    pub(super) fn recent(&self) -> impl Iterator<Item = &Event> {
        self.recent.iter()
    }

    pub(super) async fn receive(&mut self, view: &SessionConfig, viewer: &ChannelId) -> bool {
        let end = loop {
            let (end, closed) = tokio::select! {
                end = poll_fn(|cx| std::pin::Pin::new(&mut self.processes).poll_next(cx)), if !self.processes_closed => (end, &mut self.processes_closed),
                end = poll_fn(|cx| std::pin::Pin::new(&mut self.shells).poll_next(cx)), if !self.shells_closed => (end, &mut self.shells_closed),
                else => return false,
            };
            if let Some(end) = end {
                break end;
            }
            *closed = true;
        };
        if let Some(text) = description(&end, view.room.as_str()) {
            // A watch receiver may miss intermediate batches. Stable item IDs
            // let the session reconcile recently reported endings on each read.
            if self.recent.len() == 32 {
                self.recent.pop_front();
            }
            let id = format!("job-ended-{}", uuid::Uuid::new_v4());
            self.recent.push_back(Event::Item {
                conversation: view.room.as_str().into(),
                item: Item::Message(Message::new(id, viewer.as_str(), text)),
            });
        }
        true
    }
}

fn description(end: &JobEnd, room: &str) -> Option<String> {
    let (owner, agent): (String, String) = serde_json::from_str(end.owner.as_deref()?).ok()?;
    // Manual shell executions already publish their own output and outcome.
    if owner != room || agent.starts_with("user:") {
        return None;
    }
    let source = match end.tool {
        JobTool::Process => format!("Background process {}", end.process_id.as_deref()?),
        JobTool::Shell => "Shell background jobs".into(),
    };
    let outcome = match end.end {
        ProcessEnd::Stopped => "stopped".into(),
        ProcessEnd::TimedOut => "timed out".into(),
        ProcessEnd::Failed => "failed".into(),
        ProcessEnd::Exited => match (end.exit_code, end.signal) {
            (Some(code), _) => format!("exited with code {code}"),
            (_, Some(signal)) => format!("ended with signal {signal}"),
            _ => "finished".into(),
        },
    };
    Some(format!("{source} {outcome} · {agent}"))
}
