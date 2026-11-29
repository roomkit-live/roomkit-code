//! What an unattended launch writes while its turn runs, on a thread of its
//! own: its events as JSON lines on standard output, and what a person
//! should know on standard error. A reader that falls behind delays these
//! lines and nothing else: the launch goes on reading its host's events,
//! whose queue is bounded and drops a view that lets it fill.

use std::io::Write;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::JoinHandle;

use roomkit_tui::protocol::Event;

use crate::{Result, stderr::say};

enum Line {
    /// An event, as its JSON line.
    Event(String),
    /// A line for the person.
    Told(String),
}

pub(super) struct Output {
    /// The lines not written yet: as many as one turn says, which no reader
    /// makes longer.
    lines: mpsc::Sender<Line>,
    writer: JoinHandle<()>,
    /// Why the events can no longer be written, once they cannot.
    failure: Arc<OnceLock<String>>,
}

impl Output {
    pub(super) fn start() -> Self {
        let (lines, queued) = mpsc::channel();
        let failure = Arc::new(OnceLock::new());
        let failed = failure.clone();
        let writer = std::thread::spawn(move || write(&queued, &failed));
        Self {
            lines,
            writer,
            failure,
        }
    }

    /// Queues `event` as a JSON line.
    ///
    /// # Errors
    ///
    /// An earlier event could not be written: its reader left.
    pub(super) fn event(&self, event: &Event) -> Result<()> {
        self.check()?;
        let line = serde_json::to_string(event)?;
        // The writer listens until this output finishes.
        let _ = self.lines.send(Line::Event(line));
        Ok(())
    }

    /// Queues `lines` for the person.
    pub(super) fn tell(&self, lines: &[String]) {
        for line in lines {
            let _ = self.lines.send(Line::Told(line.clone()));
        }
    }

    /// # Errors
    ///
    /// An event could not be written.
    pub(super) fn check(&self) -> Result<()> {
        written(&self.failure)
    }

    /// Waits until every queued line is written.
    ///
    /// # Errors
    ///
    /// An event could not be written.
    pub(super) fn finish(self) -> Result<()> {
        let Self {
            lines,
            writer,
            failure,
        } = self;
        drop(lines);
        let _ = writer.join();
        written(&failure)
    }
}

/// Whether every event so far could be written, by `failure`.
fn written(failure: &OnceLock<String>) -> Result<()> {
    match failure.get() {
        Some(error) => Err(format!("Cannot write the events: {error}").into()),
        None => Ok(()),
    }
}

/// Writes the queued lines in order until their output finishes. Once an
/// event cannot be written, its reader left: the events after it are
/// dropped, and the person is still told the rest.
fn write(queued: &mpsc::Receiver<Line>, failure: &OnceLock<String>) {
    let mut out = std::io::stdout().lock();
    for line in queued {
        match line {
            Line::Told(text) => say(&text),
            Line::Event(json) if failure.get().is_none() => {
                let written = writeln!(out, "{json}").and_then(|()| out.flush());
                if let Err(error) = written {
                    let _ = failure.set(error.to_string());
                }
            }
            Line::Event(_) => {}
        }
    }
}
