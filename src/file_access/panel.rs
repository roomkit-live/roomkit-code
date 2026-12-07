use super::{FileAccess, Grant, Settings};
use crate::sync::lock;
use roomkit_tui::protocol::{
    Choice, Command, Event, FieldKind, FormField, FormSpec, PanelSpec, Request, SidebarAction,
    SidebarContent, SidebarEntry, SidebarSection,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};
use std::fmt::Write as _;

impl FileAccess {
    pub(crate) fn sidebar(&self, room: &str) -> SidebarSection {
        let label = crate::sync::blocking(|| self.settings()).map_or_else(
            |_| "Check settings".into(),
            |doc| {
                let current = doc.value.rooms.get(room);
                if current.is_some_and(|r| r.project_only) {
                    return "Project only".into();
                }
                let count = doc.value.project.len() + current.map_or(0, |r| r.folders.len());
                let mut label = match count {
                    0 => "Project only".into(),
                    1 => "1 additional folder".into(),
                    n => format!("{n} additional folders"),
                };
                if current.is_some_and(|r| r.scratch) {
                    label = if count == 0 {
                        "Project and scratchpad".into()
                    } else {
                        format!("{label} and scratchpad")
                    };
                }
                label
            },
        );
        SidebarSection::new(
            "File access",
            SidebarContent::Entries {
                entries: vec![
                    SidebarEntry::new(label).with_action(SidebarAction::new("access", "")),
                ],
            },
        )
        .with_action(SidebarAction::new("access", ""))
    }

    pub(crate) fn panel(
        &self,
        current: &SessionConfig,
        request: Request,
    ) -> Result<CommandResult, String> {
        let room = current.room.as_str();
        let event = match request.command {
            Command::Invoke { arguments, .. } if arguments.trim() == "dismiss" => {
                lock(&self.forms).remove(room);
                return Ok(CommandResult::Events(Vec::new()));
            }
            Command::Invoke { arguments, .. } => self.invoke(room, arguments.trim())?,
            Command::SubmitForm { form, values, .. } => {
                if !lock(&self.forms)
                    .get(room)
                    .is_some_and(|id| id == &form && !id.starts_with("empty:"))
                {
                    return Err("This form expired. Reopen /access.".into());
                }
                let write = match values.get("mode") {
                    Some("read") => false,
                    Some("write") => true,
                    _ => return Err("Choose an access mode.".into()),
                };
                let project = match values.get("scope") {
                    Some("conversation") => false,
                    Some("project") => true,
                    _ => return Err("Choose where this grant applies.".into()),
                };
                self.add(
                    room,
                    values.get("path").unwrap_or_default().trim(),
                    write,
                    project,
                )?;
                lock(&self.forms).remove(room);
                self.overview(room, 0)?
            }
            _ => return Err("Unsupported file access request.".into()),
        };
        Ok(CommandResult::Events(vec![event]))
    }

    pub(super) fn invoke(&self, room: &str, action: &str) -> Result<Event, String> {
        let previous = lock(&self.forms).remove(room);
        match action {
            "" | "list" => {}
            page if page.starts_with("page:") => {
                let page = page[5..]
                    .parse::<usize>()
                    .map_err(|_| "Invalid folder page")?;
                return self.overview(room, page);
            }
            "add" => {
                let form = folder_form();
                lock(&self.forms).insert(room.into(), form.id.clone());
                return Ok(Event::Form {
                    conversation: room.into(),
                    form,
                });
            }
            "enable" | "disable" => self.enable(room, action == "enable")?,
            "restrict" | "restore" => self.restrict(room, action == "restrict")?,
            "open" => self.open_scratch(room)?,
            "empty" => {
                let token = format!("empty:{}", uuid::Uuid::new_v4());
                lock(&self.forms).insert(room.into(), token.clone());
                return Ok(panel(
                    room,
                    "Empty the scratchpad?",
                    "All files in this conversation’s scratchpad will be permanently deleted.",
                    vec![
                        Choice::new("list", "Cancel"),
                        Choice::new(token, "Empty scratchpad"),
                    ],
                ));
            }
            token if token.starts_with("empty:") && previous.as_deref() == Some(token) => {
                self.empty(room)?
            }
            token if token.starts_with("remove:") => {
                let id = token.trim_start_matches("remove:");
                let mut doc = self.settings()?;
                let mut next = doc.value.clone();
                let removed = next
                    .project
                    .remove(id)
                    .or_else(|| next.rooms.get_mut(room)?.folders.remove(id));
                if removed.is_none() {
                    return Err("That folder grant has already been removed.".into());
                }
                doc.save(next)?;
            }
            _ => return Err("Open /access to manage folder access.".into()),
        }
        self.overview(room, 0)
    }

    fn overview(&self, room: &str, page: usize) -> Result<Event, String> {
        let Settings { project, rooms } = self.scratch_settings(room)?.value;
        let current = rooms.get(room);
        let mut body = format!(
            "Project · read/write\n{}\n\nFile access applies to native file tools. Shell, processes and MCP servers use their own permissions.",
            self.root.display()
        );
        if current.is_some_and(|r| r.project_only) {
            body.push_str("\n\nThis conversation uses only the project. Its additional folders and scratchpad are paused.");
            return Ok(panel(
                room,
                "File access",
                body,
                vec![Choice::new("restore", "Restore folder access")],
            ));
        }
        let mut actions = vec![Choice::new("add", "Add a folder")];
        actions.push(Choice::new(
            "restrict",
            "Restrict this conversation to the project",
        ));
        let mut grants: Vec<_> = project
            .iter()
            .map(|(id, g)| ("Project", id, g))
            .chain(
                current
                    .into_iter()
                    .flat_map(|r| &r.folders)
                    .map(|(id, g)| ("Conversation", id, g)),
            )
            .collect();
        grants.sort_by(|a, b| a.2.path.cmp(&b.2.path));
        folder_page(page, &grants, &mut body, &mut actions);
        if let Some(current) = current.filter(|r| r.scratch) {
            body.push_str(&format!(
                "\n\nConversation scratchpad · read/write\n{}",
                self.scratch(room, current.temporary_scratch)
                    .path(false)
                    .display()
            ));
            actions.extend([
                Choice::new("open", "Open scratchpad"),
                Choice::new("disable", "Disable scratchpad access"),
                Choice::new("empty", "Empty scratchpad…"),
            ]);
        } else {
            body.push_str("\n\nEnable a private folder for this conversation’s working files. New scratchpads live under /tmp/roomkit-code and may be cleared by the system.");
            actions.push(Choice::new("enable", "Enable conversation scratchpad"));
        }
        Ok(panel(room, "File access", body, actions))
    }
}

fn folder_page(
    page: usize,
    grants: &[(&str, &String, &Grant)],
    body: &mut String,
    actions: &mut Vec<Choice>,
) {
    const PER_PAGE: usize = 8;
    let last = grants.len().saturating_sub(1) / PER_PAGE;
    let page = page.min(last);
    for &(scope, id, grant) in grants.iter().skip(page * PER_PAGE).take(PER_PAGE) {
        let mode = if grant.write {
            "read/write"
        } else {
            "read only"
        };
        let path = grant.path.to_string_lossy();
        let _ = write!(body, "\n\n{path}\n{scope} · {mode}");
        let name = grant.path.file_name().unwrap_or_default().to_string_lossy();
        let label = format!("Revoke · {name} · {scope}");
        actions.push(
            Choice::new(
                format!("remove:{id}"),
                &label[..label.floor_char_boundary(256)],
            )
            .with_description(&path[..path.floor_char_boundary(512)]),
        );
    }
    if page > 0 {
        actions.push(Choice::new(
            format!("page:{}", page - 1),
            "Previous folders",
        ));
    }
    if page < last {
        actions.push(Choice::new(format!("page:{}", page + 1), "More folders"));
    }
}

fn panel(room: &str, title: &str, body: impl Into<String>, actions: Vec<Choice>) -> Event {
    Event::Panel {
        conversation: room.into(),
        panel: PanelSpec::new(uuid::Uuid::new_v4().to_string(), "access", title, body)
            .with_actions(actions)
            .with_dismiss("dismiss"),
    }
}

fn folder_form() -> FormSpec {
    let choice = |field, label, choices: Vec<Choice>, default| {
        FormField::new(field, label, FieldKind::Choice { choices }).with_value(default)
    };
    FormSpec::new(
        uuid::Uuid::new_v4().to_string(),
        "access",
        "Add folder access",
        vec![
            FormField::new("path", "Folder path", FieldKind::Text)
                .required()
                .with_help("Enter the absolute path to an existing folder."),
            choice(
                "mode",
                "Access",
                vec![
                    Choice::new("read", "Read only"),
                    Choice::new("write", "Read and write"),
                ],
                "read",
            ),
            choice(
                "scope",
                "Applies to",
                vec![
                    Choice::new("conversation", "This conversation"),
                    Choice::new("project", "All conversations in this project"),
                ],
                "conversation",
            ),
        ],
    )
    .with_description("Revoking access later keeps the folder and its files.")
    .with_dismiss("list")
}
