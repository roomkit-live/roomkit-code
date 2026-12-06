//! The `/processes` panel: what its actions do and what it shows.
use std::num::NonZeroUsize;

use crate::exit_summary::elapsed;
use roomkit::RoomKit;
use roomkit::model::ChannelId;
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tools_process::{ProcessChunk, ProcessReadInput, ProcessState, ProcessStopInput};
use roomkit_tui::protocol::{
    Choice, Event, PanelDetail, PanelSection, PanelSpec, SettingRole, SidebarTone,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};
use tokio_util::sync::CancellationToken;

use super::{Job, Processes};

use crate::panel_action::Verb;

const PAGE: u64 = 4096;
const GONE: &str = "Process is no longer available to this view";

#[derive(Clone)]
pub(super) struct Panel {
    id: String,
    room: String,
    agent: String,
    selected: Option<String>,
    finished: bool,
    offsets: Option<(u64, u64)>, // None follows the tail; Some reads fixed pages.
}

impl Panel {
    /// Whether `current`'s view opened this panel.
    pub(super) fn belongs_to(&self, current: &SessionConfig) -> bool {
        self.room == current.room.as_str() && self.agent == current.agent.as_str()
    }

    /// Shows the list, or process `selected` from its latest output.
    fn select(&mut self, selected: Option<String>) {
        self.selected = selected;
        self.offsets = None;
    }
}

impl Processes {
    pub async fn handle(
        &self,
        kit: &RoomKit<SqliteStore>,
        viewer: &ChannelId,
        current: &SessionConfig,
        arguments: &str,
    ) -> Result<CommandResult, String> {
        let observation = self.panel.borrow().0;
        let _navigation = self.navigation.lock().await;
        let jobs = self.jobs(kit, viewer, current).await;
        let mut panel = match crate::panel_action::addressed(arguments) {
            None => open(current, arguments, &jobs)?,
            Some((id, verb)) => match self.act(current, id, verb, &jobs).await? {
                Some(panel) => panel,
                None => {
                    self.show_panel(observation, None)?;
                    return Ok(CommandResult::Events(Vec::new()));
                }
            },
        };
        // Fresh identity for every navigation/action prevents late refreshes and
        // double clicks from applying to another command or output page.
        panel.id = uuid::Uuid::new_v4().to_string();
        let jobs = self.jobs(kit, viewer, current).await;
        let spec = self.render(&panel, &jobs).await;
        self.show_panel(observation, Some(panel))?;
        Ok(CommandResult::Events(vec![Event::Panel {
            conversation: current.room.as_str().into(),
            panel: spec,
        }]))
    }

    fn show_panel(&self, observation: uuid::Uuid, panel: Option<Panel>) -> Result<(), String> {
        let shown = self.panel.send_if_modified(move |(active, shown)| {
            if *active != observation {
                return false;
            }
            *shown = panel;
            true
        });
        shown
            .then_some(())
            .ok_or_else(|| "This process action belongs to an older view".into())
    }

    /// The open panel `id` once `action` applies to it; none once dismissed.
    async fn act(
        &self,
        current: &SessionConfig,
        id: &str,
        verb: Verb<'_>,
        jobs: &[Job],
    ) -> Result<Option<Panel>, String> {
        let mut panel = self
            .panel
            .borrow()
            .1
            .clone()
            .ok_or("This process panel is no longer open")?;
        if id != panel.id || !panel.belongs_to(current) {
            return Err("This process action belongs to an older view".into());
        }
        match verb {
            Verb::Dismiss => return Ok(None),
            Verb::List => panel.select(None),
            Verb::Own("finished" | "running") if panel.selected.is_none() => {
                panel.finished = verb == Verb::Own("finished");
            }
            Verb::Open(id) => {
                if !listed(jobs, id) {
                    return Err(GONE.into());
                }
                panel.select(Some(id.into()));
            }
            Verb::Own(action) => self.act_on_selected(&mut panel, action, jobs).await?,
        }
        Ok(Some(panel))
    }

    /// Applies `action` to the panel's selected process.
    async fn act_on_selected(
        &self,
        panel: &mut Panel,
        action: &str,
        jobs: &[Job],
    ) -> Result<(), String> {
        let job = jobs
            .iter()
            .find(|j| Some(&j.process.status.process_id) == panel.selected.as_ref())
            .ok_or(GONE)?;
        match action {
            "stop" | "forget" => {
                let forget = action == "forget";
                self.stop(job, forget).await?;
                if forget {
                    panel.select(None);
                }
            }
            "tail" => panel.offsets = None,
            "first" => panel.offsets = Some(first_page(job)),
            "previous" => panel.offsets = Some(previous_page(panel, job)),
            "next" => panel.offsets = next_page(panel, job),
            _ => return Err("Unknown process action".into()),
        }
        Ok(())
    }

    /// Stops `job` and, with `forget`, removes the record of its finished run.
    async fn stop(&self, job: &Job, forget: bool) -> Result<(), String> {
        if !job.writable {
            return Err("This conversation is read-only".into());
        }
        if forget && job.process.status.state != ProcessState::Finished {
            return Err("Stop the process before forgetting its record".into());
        }
        self.manager
            .stop(
                job.process.owner.as_deref(),
                ProcessStopInput {
                    process_id: job.process.status.process_id.clone(),
                    forget,
                },
                &CancellationToken::new(),
            )
            .await
            .map_err(|_| "Could not stop or forget this process")?;
        Ok(())
    }

    pub(super) async fn render(&self, panel: &Panel, jobs: &[Job]) -> PanelSpec {
        let mut spec = PanelSpec::new(
            panel.id.clone(),
            "processes",
            "Background processes · Commands started by agents in this application",
            "",
        )
        .with_dismiss(Verb::Dismiss.to(&panel.id));
        let Some(id) = &panel.selected else {
            list(&mut spec, panel, jobs);
            if !self.gui
                && let Some(title) = &spec.empty_title
            {
                spec.body = format!("{title}\n{}", spec.body);
            }
            return spec;
        };
        let back = if panel.finished {
            "Back to finished processes"
        } else {
            "Back to running processes"
        };
        spec.actions
            .push(choice(panel, Verb::List, back, "").with_setting("", SettingRole::Back, ""));
        let Some(job) = jobs.iter().find(|j| &j.process.status.process_id == id) else {
            return spec.with_empty_state(
                "Process unavailable",
                "This process is no longer retained or accessible.",
            );
        };
        spec.title = format!("Process details · {}", state(job));
        let mut command = PanelSection::new("Command", "");
        command
            .details
            .push(PanelDetail::new("Command", &job.process.command).mono());
        let execution = details(job);
        let output = self.output(panel, job).await;
        spec.body = format!(
            "Command: {}\n{}\n\n{}",
            job.process.command, execution.body, output.body
        );
        for field in &output.details {
            spec.body
                .push_str(&format!("\n{}\n{}", field.label, field.value));
        }
        spec.sections = vec![command, execution, output];
        spec.actions.extend(job_actions(panel, job));
        spec
    }

    /// The page of `job`'s output that `panel` shows.
    async fn output(&self, panel: &Panel, job: &Job) -> PanelSection {
        let (stdout, stderr) = offsets(panel, job);
        let read = self
            .manager
            .read(
                job.process.owner.as_deref(),
                ProcessReadInput {
                    stdout_offset: stdout,
                    stderr_offset: stderr,
                    max_bytes: NonZeroUsize::new(PAGE as usize),
                    ..ProcessReadInput::new(job.process.status.process_id.clone())
                },
                &CancellationToken::new(),
            )
            .await;
        let Ok(output) = read else {
            return PanelSection::new("Output", "Output is no longer available.")
                .with_tone(SidebarTone::Warning);
        };
        let mut section = PanelSection::new(
            "Output",
            match (panel.offsets, job.process.status.state) {
                (Some(_), _) => "Fixed output page",
                (None, ProcessState::Running) => "Following latest output",
                _ => "Final output",
            },
        );
        if panel.offsets.is_none() && job.process.status.state == ProcessState::Running {
            section.tone = SidebarTone::Accent;
        }
        for (name, stream) in [
            ("stdout", &output.data.stdout),
            ("stderr", &output.data.stderr),
        ] {
            if stream.total_bytes > 0 {
                section.details.push(chunk(name, stream));
            }
        }
        if section.details.is_empty() {
            section.body = if job.process.status.state == ProcessState::Running {
                "Waiting for the command to write to stdout or stderr."
            } else {
                "This command finished without writing to stdout or stderr."
            }
            .into();
        }
        section
    }
}

/// A new panel on `current`'s view: the list, or process `arguments` when
/// this view can see it.
fn open(current: &SessionConfig, arguments: &str, jobs: &[Job]) -> Result<Panel, String> {
    let selected = if arguments.is_empty() {
        None
    } else {
        Some(
            jobs.iter()
                .find(|j| j.process.status.process_id == arguments)
                .ok_or(GONE)?,
        )
    };
    Ok(Panel {
        // `handle` gives every panel it shows a fresh identity.
        id: String::new(),
        room: current.room.to_string(),
        agent: current.agent.to_string(),
        finished: selected.is_some_and(|j| j.process.status.state == ProcessState::Finished),
        selected: selected.map(|j| j.process.status.process_id.clone()),
        offsets: None,
    })
}

/// Whether process `id` is one of `jobs`.
fn listed(jobs: &[Job], id: &str) -> bool {
    jobs.iter().any(|job| job.process.status.process_id == id)
}

/// The choice that sends `value` back to `panel`.
fn choice(panel: &Panel, verb: Verb<'_>, label: &str, description: &str) -> Choice {
    Choice::new(verb.to(&panel.id), label).with_description(description)
}

/// The active list stays focused on running work. A separate view exposes retained results.
fn list(spec: &mut PanelSpec, panel: &Panel, jobs: &[Job]) {
    let finished = jobs
        .iter()
        .filter(|j| j.process.status.state == ProcessState::Finished)
        .count();
    let group = if panel.finished {
        "Finished"
    } else {
        "Running"
    };
    if panel.finished {
        spec.title = "Finished processes · Output retained for this application session".into();
    }
    for job in jobs
        .iter()
        .rev()
        .filter(|j| (j.process.status.state == ProcessState::Finished) == panel.finished)
    {
        let p = &job.process;
        let command = p.command.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = if command.len() > 96 {
            format!("{}…", &command[..command.floor_char_boundary(93)])
        } else {
            command
        };
        let description = format!(
            "{} · {} · {}",
            job.conversation,
            job.agent,
            elapsed(p.elapsed)
        );
        let description: String = description.chars().take(120).collect();
        spec.actions.push(
            choice(
                panel,
                Verb::Open(&p.status.process_id),
                &format!("{label} · {}", state(job)),
                &description,
            )
            .with_setting(group, SettingRole::Row, state(job)),
        );
    }
    if spec.actions.is_empty() {
        let (title, help) = if panel.finished {
            (
                "No finished processes",
                "Finished commands appear here while their output is retained.",
            )
        } else {
            (
                "No running processes",
                "When an agent starts a command in the background, you can follow its output or stop it here.",
            )
        };
        spec.empty_title = Some(title.into());
        spec.body = help.into();
    } else {
        spec.body = format!(
            "{} {}. Select a command to inspect its output.",
            spec.actions.len(),
            if panel.finished {
                "finished"
            } else {
                "running"
            }
        );
    }
    if panel.finished {
        spec.actions.push(
            choice(panel, Verb::Own("running"), "Running processes", "").with_setting(
                "",
                SettingRole::Back,
                "",
            ),
        );
    } else if finished > 0 {
        spec.actions.push(
            choice(
                panel,
                Verb::Own("finished"),
                &format!("Finished ({finished})"),
                "View retained results",
            )
            .with_setting("", SettingRole::Toolbar, ""),
        );
    }
}

fn details(job: &Job) -> PanelSection {
    let p = &job.process;
    let mut facts = vec![
        PanelDetail::new("Agent", &job.agent),
        PanelDetail::new("Conversation", &job.conversation),
        PanelDetail::new("Directory", &p.status.cwd).mono(),
        PanelDetail::new("Elapsed", elapsed(p.elapsed)),
        PanelDetail::new(
            "Time limit",
            elapsed(std::time::Duration::from_millis(p.status.timeout_ms)),
        ),
    ];
    if let Some(code) = p.status.exit_code {
        facts.push(PanelDetail::new("Exit code", code.to_string()));
    }
    if let Some(signal) = p.status.signal {
        facts.push(PanelDetail::new("Signal", signal.to_string()));
    }
    if let Some(error) = &p.status.error {
        facts.push(PanelDetail::new("Capture / cleanup", error));
    }
    PanelSection::from_details("Execution", facts)
}

/// The choices on `job`: stop or forget it in a writable conversation, then
/// page through its output.
fn job_actions(panel: &Panel, job: &Job) -> Vec<Choice> {
    let mut actions = Vec::new();
    if job.writable {
        let (verb, label, help) = if job.process.status.state == ProcessState::Running {
            (
                "stop",
                "Stop process",
                "Terminate the command and its process group",
            )
        } else {
            (
                "forget",
                "Remove from history",
                "Remove this process and its retained output",
            )
        };
        actions.push(choice(panel, Verb::Own(verb), label, help).with_setting(
            "",
            SettingRole::Destructive,
            "",
        ));
    }
    let position = offsets(panel, job);
    let mut page = |verb, label| {
        actions.push(choice(panel, Verb::Own(verb), label, "").with_setting(
            "Output",
            SettingRole::Toolbar,
            "",
        ))
    };
    if previous_page(panel, job) != position {
        page("first", "First page");
        page("previous", "Previous page");
    }
    if panel.offsets.is_some() {
        if position != last_page(job) {
            page("next", "Next page");
        }
        page("tail", "Latest output");
    }
    actions
}

/// The first retained byte of each stream.
fn first_page(job: &Job) -> (u64, u64) {
    let status = &job.process.status;
    (status.stdout_retained_from, status.stderr_retained_from)
}

/// The page before the shown one, from the first retained byte at the
/// earliest.
fn previous_page(panel: &Panel, job: &Job) -> (u64, u64) {
    let status = &job.process.status;
    let (out, err) = offsets(panel, job);
    (
        out.saturating_sub(PAGE).max(status.stdout_retained_from),
        err.saturating_sub(PAGE).max(status.stderr_retained_from),
    )
}

/// The page after the shown one, the last page at the latest. Once there,
/// none: the panel follows the latest output, which is that page, rather
/// than show an empty one past the end.
fn next_page(panel: &Panel, job: &Job) -> Option<(u64, u64)> {
    let (out, err) = panel.offsets?;
    let (last_out, last_err) = last_page(job);
    let next = (
        out.saturating_add(PAGE).min(last_out),
        err.saturating_add(PAGE).min(last_err),
    );
    (next != (last_out, last_err)).then_some(next)
}

/// The last page of each stream, which following the latest output shows.
fn last_page(job: &Job) -> (u64, u64) {
    let status = &job.process.status;
    (
        status
            .stdout_bytes
            .saturating_sub(PAGE)
            .max(status.stdout_retained_from),
        status
            .stderr_bytes
            .saturating_sub(PAGE)
            .max(status.stderr_retained_from),
    )
}

fn offsets(panel: &Panel, job: &Job) -> (u64, u64) {
    panel.offsets.unwrap_or_else(|| last_page(job))
}

fn state(job: &Job) -> &'static str {
    use roomkit_tools_process::ProcessEnd;
    match (job.process.status.state, job.process.status.end) {
        (ProcessState::Running, _) => "Running",
        (_, Some(ProcessEnd::Stopped)) => "Stopped",
        (_, Some(ProcessEnd::TimedOut)) => "Timed out",
        (_, Some(ProcessEnd::Failed)) => "Failed",
        _ if job.process.status.exit_code == Some(0) => "Completed",
        _ if job.process.status.exit_code.is_some_and(|code| code != 0)
            || job.process.status.signal.is_some() =>
        {
            "Failed"
        }
        _ => "Finished",
    }
}

fn chunk(name: &str, stream: &ProcessChunk) -> PanelDetail {
    let mut label = name.to_owned();
    if stream.offset > 0 || stream.has_more || stream.omitted_bytes > 0 {
        label.push_str(&format!(
            " · bytes {}–{} / {}",
            stream.offset, stream.next_offset, stream.total_bytes
        ));
        if stream.has_more {
            label.push_str(" · more available");
        }
        if stream.omitted_bytes > 0 {
            label.push_str(&format!(
                " · {} earlier bytes discarded",
                stream.omitted_bytes
            ));
        }
    }
    PanelDetail::new(label, &stream.text).mono()
}
