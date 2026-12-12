//! The sidebar section and the `/files` panel.

use roomkit_tui::protocol::{
    Choice, Event, PanelSpec, SidebarAction, SidebarContent, SidebarEntry, SidebarSection,
    SidebarTone,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};

use super::Files;
use super::record::{Change, Changed, RETAINED, Record};

/// Most recent changes listed in the sidebar; `/files` lists as many as
/// its panel holds.
pub(super) const SIDEBAR_ENTRIES: usize = 8;

/// The most bytes of a panel's body: the terminal shows no panel past it.
const BODY_BYTES: usize = 65_536;
/// What the body keeps free under its changes for the heading of the files
/// only read and the two lines that count what was left out.
const BODY_RESERVE: usize = 256;

impl Files {
    pub async fn sidebar(&self, room: &str) -> SidebarSection {
        let record = self.record(room).await;
        let open = || SidebarAction::new("files", "");
        let links = self.explorer();
        let changes = record.changes();
        let mut entries: Vec<_> = changes
            .iter()
            .take(SIDEBAR_ENTRIES)
            .map(|c| {
                SidebarEntry::new(label(&c.path))
                    .with_detail(status(c))
                    .with_tone(tone(c.change))
                    .with_action(
                        if links && c.change != Change::Deleted && link_fits(&c.path, 256) {
                            SidebarAction::new("files", format!("open:{}", c.path))
                        } else {
                            open()
                        },
                    )
            })
            .collect();
        if changes.len() > SIDEBAR_ENTRIES {
            let more = changes.len() - SIDEBAR_ENTRIES;
            entries.push(
                SidebarEntry::new(format!("{more} more"))
                    .with_tone(SidebarTone::Muted)
                    .with_action(open()),
            );
        }
        if changes.is_empty() {
            entries.push(SidebarEntry::new("No files changed").with_tone(SidebarTone::Muted));
        }
        let reads = record.reads().len();
        if reads > 0 {
            entries.push(
                SidebarEntry::new(format!("{reads} {} read", plural(reads, "file")))
                    .with_tone(SidebarTone::Muted)
                    .with_action(open()),
            );
        }
        if record.untracked {
            entries.push(
                SidebarEntry::new("Shell changes not tracked")
                    .with_detail("Project too large to compare")
                    .with_tone(SidebarTone::Warning),
            );
        }
        SidebarSection::new("Files", SidebarContent::Entries { entries }).with_action(open())
    }

    pub async fn panel(
        &self,
        view: &SessionConfig,
        arguments: &str,
    ) -> Result<CommandResult, String> {
        let explorer = self.explorer();
        let page = match arguments {
            "" => explorer.then_some(0),
            "dismiss" => return Ok(CommandResult::Events(Vec::new())),
            "all" if explorer => None,
            other if explorer => Some(
                other
                    .strip_prefix("page:")
                    .and_then(|page| page.parse::<usize>().ok())
                    .filter(|&page| page <= 2 * RETAINED / PAGE_SIZE)
                    .ok_or("Use /files without arguments")?,
            ),
            _ => return Err("Use /files without arguments".into()),
        };
        let record = self.record(view.room.as_str()).await;
        let (content, actions) = match page {
            Some(page) => explorer_page(&record, page),
            None => (body(&record), Vec::new()),
        };
        Ok(CommandResult::Events(vec![Event::Panel {
            conversation: view.room.as_str().into(),
            panel: PanelSpec::new(
                uuid::Uuid::new_v4().to_string(),
                "files",
                "Files · this conversation",
                content,
            )
            .with_actions(actions)
            .with_dismiss("dismiss"),
        }]))
    }
}

// The action value carries only a relative path, never an external grant.
pub(super) fn project_path(path: &str) -> bool {
    !path
        .chars()
        .any(|c| c.is_control() || crate::sessions::names::reorders(c))
        && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
        && std::path::Path::new(path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

fn link_fits(path: &str, limit: usize) -> bool {
    path.len() + "open:".len() <= limit && project_path(path)
}

// Reserve actions for navigation and the full report (64 actions per panel).
const PAGE_SIZE: usize = 60;

pub(super) fn explorer_page(record: &Record, page: usize) -> (String, Vec<Choice>) {
    let changes = record.changes();
    let reads = record.reads();
    let changed = changes
        .iter()
        .filter(|c| c.change != Change::Deleted && link_fits(&c.path, 1024))
        .map(|c| (c.path.as_str(), status(c)));
    let read = reads
        .iter()
        .filter(|path| link_fits(path, 1024))
        .map(|&path| (path, "Read only".into()));
    let files: Vec<_> = changed.chain(read).collect();
    if files.is_empty() {
        return (body(record), Vec::new());
    }
    let pages = files.len().div_ceil(PAGE_SIZE);
    let page = page.min(pages - 1);
    let mut content = introduction(record);
    content.push_str(&format!("
Changed ({}) · Read only ({})
Open a project file in a read-only tab. The full report includes deleted files and paths outside the project.
", changes.len(), reads.len()));
    let mut actions = Vec::new();
    if pages > 1 {
        content.push_str(&format!(
            "Page {} of {pages}
",
            page + 1
        ));
    }
    if page > 0 {
        actions.push(Choice::new(format!("page:{}", page - 1), "Previous page"));
    }
    actions.extend(
        files
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|(path, description)| {
                Choice::new(format!("open:{path}"), label(path)).with_description(description)
            }),
    );
    if page + 1 < pages {
        actions.push(Choice::new(format!("page:{}", page + 1), "Next page"));
    }
    actions.push(Choice::new("all", "View full report"));
    (content, actions)
}

fn introduction(record: &Record) -> String {
    let mut body = String::from(
        "Files this conversation's agents changed, newest first. File tools report their own changes. A shell command's are found by comparing the project before and after it: anything that changed meanwhile is credited to it, including a background process, an editor or another instance. Between commands, background processes are not followed.\n",
    );
    let notes = [
        (
            record.untracked,
            "Some shell commands ran in a project too large to compare.".to_owned(),
        ),
        (
            record.trimmed,
            format!("Only the latest {RETAINED} changed and {RETAINED} read files are kept."),
        ),
        (
            record.offline,
            "The saved list could not be read; it shows changes since then and is not saved."
                .to_owned(),
        ),
        (
            record.unsaved,
            "This list could not be saved and may not survive a restart.".to_owned(),
        ),
    ];
    for (_, note) in notes.iter().filter(|(shown, _)| *shown) {
        body.push_str(note);
        body.push('\n');
    }
    body
}

pub(super) fn body(record: &Record) -> String {
    let mut body = introduction(record);
    let changes = record.changes();
    body.push_str(&format!("\nChanged ({})\n", changes.len()));
    if changes.is_empty() {
        body.push_str("  None yet\n");
    }
    let changes = changes
        .iter()
        .map(|change| format!("  {:<16} {}\n", status(change), change.path));
    list(&mut body, changes, BODY_BYTES - BODY_RESERVE);
    let reads = record.reads();
    body.push_str(&format!("\nRead only ({})\n", reads.len()));
    let reads = reads.iter().map(|path| format!("  {path}\n"));
    list(&mut body, reads, BODY_BYTES - BODY_RESERVE / 2);
    body
}

/// Adds `lines` to `body` while it stays within `limit` bytes, then a line
/// that counts those left out.
fn list(body: &mut String, lines: impl ExactSizeIterator<Item = String>, limit: usize) {
    let total = lines.len();
    let mut shown = 0;
    for line in lines {
        if body.len() + line.len() > limit {
            break;
        }
        body.push_str(&line);
        shown += 1;
    }
    if shown < total {
        body.push_str(&format!("  … {} more not shown\n", total - shown));
    }
}

/// `path` within the size of a sidebar label, past which the terminal
/// refuses the whole sidebar: its end is kept, where the file's name is.
fn label(path: &str) -> String {
    use roomkit_tui::protocol::limits::MAX_LABEL_BYTES;
    if path.len() <= MAX_LABEL_BYTES {
        return path.to_owned();
    }
    let kept = path.ceil_char_boundary(path.len() - (MAX_LABEL_BYTES - "…".len()));
    format!("…{}", &path[kept..])
}

pub(super) fn status(change: &Changed) -> String {
    let label = match change.change {
        Change::Created => "Created",
        Change::Modified => "Modified",
        Change::Deleted => "Deleted",
    };
    if change.shell {
        format!("{label} · shell")
    } else {
        label.into()
    }
}

fn tone(change: Change) -> SidebarTone {
    match change {
        Change::Created => SidebarTone::Success,
        Change::Modified => SidebarTone::Accent,
        Change::Deleted => SidebarTone::Warning,
    }
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        word.into()
    } else {
        format!("{word}s")
    }
}
