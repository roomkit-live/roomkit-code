//! Worker availability, advertised profiles and placements for the current conversation.
use super::{Scheduler, registry::Row};
use roomkit_tui::protocol::{
    Choice, Event, PanelDetail, PanelSection, PanelSpec, SettingRole, SidebarTone,
};
use roomkit_tui_engine::{CommandResult, SessionConfig};

const COMMAND: &str = "executors";
// Leave space for paging and workspace actions within the terminal's 500-choice limit.
const PAGE_SIZE: usize = 495;

fn toolbar(value: &str, label: &str) -> Choice {
    Choice::new(value, label).with_setting("", SettingRole::Toolbar, "")
}

fn back(value: &str, label: impl Into<String>) -> Choice {
    Choice::new(value, label).with_setting("", SettingRole::Back, "")
}

fn controls() -> Vec<Choice> {
    vec![
        toolbar("tasks", "Task placements")
            .with_description("See which workers are handling this conversation’s tasks"),
        toolbar("refresh", "Refresh").with_description("Reload worker availability"),
        toolbar("configure", "Configure this workspace"),
    ]
}

fn screen(room: &str, panel: PanelSpec) -> CommandResult {
    CommandResult::Events(vec![Event::Panel {
        conversation: room.into(),
        panel: panel.with_dismiss("dismiss"),
    }])
}

fn panel_spec(title: &str, body: &str) -> PanelSpec {
    PanelSpec::new(uuid::Uuid::new_v4().to_string(), COMMAND, title, body)
}

fn empty(
    room: &str,
    title: &str,
    heading: &str,
    help: &str,
    actions: Vec<Choice>,
) -> CommandResult {
    screen(
        room,
        panel_spec(title, "")
            .with_empty_state(heading, help)
            .with_actions(actions),
    )
}

pub(crate) async fn panel(
    pool: Option<&Scheduler>,
    current: &SessionConfig,
    arguments: &str,
) -> Result<CommandResult, String> {
    let room = current.room.as_str();
    if arguments == "dismiss" {
        return Ok(CommandResult::Events(vec![]));
    }
    let Some(pool) = pool else {
        return Ok(empty(
            room,
            "Executors · This workspace",
            "Remote scheduling is off",
            "Tasks currently run on this machine. Configure a shared Redis connection and pool group to delegate work to other machines.",
            vec![toolbar("configure", "Configure this workspace")],
        ));
    };
    let title = format!("Executors · {} · beta", pool.group());
    if arguments == "tasks" {
        return Ok(placements(room, pool));
    }
    let rows = match pool.inventory().rows().await {
        Ok(rows) => rows,
        Err(reason) => {
            let message =
                format!("{reason}. Check the Redis connection and pool group, then refresh.");
            return Ok(screen(
                room,
                panel_spec(&title, &message)
                    .with_sections(vec![
                        PanelSection::new("Worker inventory unavailable", &message)
                            .with_tone(SidebarTone::Error),
                    ])
                    .with_actions(controls()),
            ));
        }
    };
    if let Some(name) = arguments.strip_prefix("worker:") {
        return Ok(worker_details(room, &rows, name));
    }
    if let Some(target) = arguments.strip_prefix("profiles:") {
        let (name, page) = target.split_once('/').unwrap_or((target, "0"));
        return Ok(profile_picker(room, &rows, name, page.parse().unwrap_or(0)));
    }
    if let Some((name, id)) = arguments
        .strip_prefix("profile:")
        .and_then(|s| s.split_once('/'))
    {
        return Ok(profile_details(room, &rows, name, id));
    }
    let page = arguments
        .strip_prefix("page:")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok(directory(room, &title, rows, page))
}

fn placements(room: &str, pool: &Scheduler) -> CommandResult {
    let (active, recent) = pool.queue.report(room);
    let actions = vec![
        back("refresh", "All executors"),
        toolbar("tasks", "Refresh"),
    ];
    if active.is_empty() && recent.is_empty() {
        return empty(
            room,
            "Task placements",
            "No remote tasks in this conversation",
            "When an agent delegates work to the pool, its waiting reason or assigned worker appears here.",
            actions,
        );
    }
    let sections = [("Active tasks", active), ("Recent placements", recent)]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(title, rows)| PanelSection::new(title, rows.join("\n")))
        .collect();
    report(
        room,
        "Task placements · This conversation",
        sections,
        actions,
    )
}

fn directory(room: &str, title: &str, mut rows: Vec<Row>, page: usize) -> CommandResult {
    if rows.is_empty() {
        return empty(
            room,
            title,
            "No workers registered",
            "On the machine that will run tasks, configure the same pool group and Redis connection, then start roomkit-code --executor. Refresh to see it here.",
            controls(),
        );
    }
    rows.sort_by(|a, b| {
        b.online()
            .cmp(&a.online())
            .then_with(|| (b.free_slots() > 0).cmp(&(a.free_slots() > 0)))
            .then_with(|| a.worker.name.cmp(&b.worker.name))
    });
    let online = rows.iter().filter(|r| r.online()).count();
    let last = (rows.len() - 1) / PAGE_SIZE;
    let page = page.min(last);
    let mut choices: Vec<_> = rows
        .iter()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(worker_choice)
        .collect();
    if page < last {
        choices.push(toolbar(&format!("page:{}", page + 1), "More executors"));
    }
    if page > 0 {
        choices.push(toolbar(&format!("page:{}", page - 1), "Previous executors"));
    }
    choices.extend(controls());
    CommandResult::Events(vec![Event::Choices {
        conversation: room.into(),
        command: COMMAND.into(),
        title: format!("{title} · {online}/{} online", rows.len()),
        choices,
    }])
}

fn worker_status(row: &Row) -> &'static str {
    if !row.online() {
        "Offline"
    } else if row.free_slots() == 0 {
        "Busy"
    } else {
        "Online"
    }
}

fn worker_choice(row: &Row) -> Choice {
    let w = &row.worker;
    let free = row.free_slots();
    let status = worker_status(row);
    let mut description = format!("{} / {}", w.os, w.arch);
    if row.online() {
        description.push_str(&format!(
            " · {free}/{} slots free · {:.1} GiB available",
            w.slots,
            w.metrics.available_mib as f64 / 1024.0
        ));
    }
    for (k, v) in &w.labels {
        description.push_str(&format!(" · {k}={v}"));
    }
    Choice::new(
        format!("worker:{}", w.name),
        format!("{} · {status}", w.name),
    )
    .with_description(description)
    .with_setting("Workers", SettingRole::Row, status)
}

fn report(
    room: &str,
    title: &str,
    sections: Vec<PanelSection>,
    actions: Vec<Choice>,
) -> CommandResult {
    let body = sections
        .iter()
        .map(|s| format!("{}\n{}", s.title, s.body))
        .collect::<Vec<_>>()
        .join("\n\n");
    screen(
        room,
        panel_spec(title, &body[..body.floor_char_boundary(65_536)])
            .with_sections(sections)
            .with_actions(actions),
    )
}

mod worker;
use worker::{profile_details, profile_picker, worker_details};

#[cfg(test)]
mod tests;
