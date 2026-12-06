//! Machine capacity, advertised agent profiles and their tools.
use super::*;
use crate::remote::pool::{CARGO_TEST, WorkerProfile};

pub(super) fn worker_details(room: &str, rows: &[Row], name: &str) -> CommandResult {
    let Some(row) = rows.iter().find(|r| r.worker.name == name) else {
        return empty(
            room,
            "Executor details",
            "Worker no longer registered",
            "Refresh the directory to see which machines are available.",
            vec![back("refresh", "All executors")],
        );
    };
    let w = &row.worker;
    let status = worker_status(row);
    let mut sections = resource_sections(row);
    let mut actions = Vec::new();
    if w.profiles.is_empty() {
        sections.push(PanelSection::new(
            "Agent profiles",
            w.model
                .as_deref()
                .unwrap_or("No profiles reported by this worker."),
        ));
    } else if w.profiles.len() <= 5 {
        actions.extend(
            w.profiles
                .iter()
                .enumerate()
                .map(|(i, p)| profile_choice(name, p, i == 0)),
        );
    } else {
        actions.push(
            Choice::new(
                format!("profiles:{name}"),
                format!("Browse {} profiles", w.profiles.len()),
            )
            .with_setting("Agent profiles", SettingRole::Row, ""),
        );
    }
    actions.push(back("refresh", "All executors"));
    report(room, &format!("{name} · {status}"), sections, actions)
}

pub(super) fn resource_sections(row: &Row) -> Vec<PanelSection> {
    let w = &row.worker;
    let mut machine = vec![
        PanelDetail::new("Workspace", w.workspace_display()),
        PanelDetail::new("System", format!("{} / {}", w.os, w.arch)),
        PanelDetail::new("Version", w.version.as_deref().unwrap_or("Not reported")),
    ];
    if let Some(host) = &w.host_os {
        machine.push(PanelDetail::new("Physical host OS", host));
    }
    if let Some(checkout) = &w.checkout {
        machine.push(PanelDetail::new("Git checkout", checkout.display()));
    }
    if w.supports_commit_tests()
        && w.profiles
            .iter()
            .any(|p| p.tools.iter().any(|t| t == CARGO_TEST))
    {
        machine.push(PanelDetail::new(
            "Commit tests",
            "Isolated checkout with cargo_test",
        ));
    }
    if !w.labels.is_empty() {
        machine.push(PanelDetail::new(
            "Placement labels",
            w.labels
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    let mut capacity = vec![PanelDetail::new(
        "Task slots",
        if row.online() {
            format!("{}/{} slots free", row.free_slots(), w.slots)
        } else {
            format!("{} configured · offline", w.slots)
        },
    )];
    let m = &w.metrics;
    capacity.push(PanelDetail::new(
        "Available memory",
        format!("{:.1} GiB", m.available_mib as f64 / 1024.),
    ));
    if m.cpus > 0 {
        capacity.push(PanelDetail::new("CPU cores", m.cpus.to_string()));
    }
    if let Some(busy) = m.busy {
        capacity.push(PanelDetail::new("CPU usage", format!("{busy}%")));
    }
    if let Some(load) = m.load {
        capacity.push(PanelDetail::new("Load average", format!("{load:.2}")));
    }
    vec![
        PanelSection::from_details(
            if row.online() {
                "Capacity"
            } else {
                "Last reported capacity"
            },
            capacity,
        ),
        PanelSection::from_details("Machine", machine),
    ]
}

fn profile_name(p: &WorkerProfile) -> &str {
    if p.label.trim().is_empty() {
        &p.id
    } else {
        &p.label
    }
}

fn profile_choice(name: &str, p: &WorkerProfile, default: bool) -> Choice {
    let label = profile_name(p);
    let label = &label[..label.floor_char_boundary(240)];
    Choice::new(
        format!("profile:{name}/{}", p.id),
        if default {
            format!("{label} · Default")
        } else {
            label.to_owned()
        },
    )
    .with_description(&p.model[..p.model.floor_char_boundary(512)])
    .with_setting(
        "Agent profiles",
        SettingRole::Row,
        if default { "Default" } else { "" },
    )
}

pub(super) fn profile_picker(room: &str, rows: &[Row], name: &str, page: usize) -> CommandResult {
    let Some(row) = rows.iter().find(|r| r.worker.name == name) else {
        return worker_details(room, rows, name);
    };
    let profiles = &row.worker.profiles;
    let last = profiles.len().saturating_sub(1) / PAGE_SIZE;
    let page = page.min(last);
    let mut choices: Vec<_> = profiles
        .iter()
        .enumerate()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|(i, p)| profile_choice(name, p, i == 0))
        .collect();
    if page < last {
        choices.push(toolbar(
            &format!("profiles:{name}/{}", page + 1),
            "More profiles",
        ));
    }
    if page > 0 {
        choices.push(toolbar(
            &format!("profiles:{name}/{}", page - 1),
            "Previous profiles",
        ));
    }
    choices.push(back(&format!("worker:{name}"), format!("Back to {name}")));
    CommandResult::Events(vec![Event::Choices {
        conversation: room.into(),
        command: COMMAND.into(),
        title: format!("Agent profiles · {name}"),
        choices,
    }])
}

pub(super) fn profile_details(room: &str, rows: &[Row], name: &str, id: &str) -> CommandResult {
    let actions = vec![
        back(&format!("worker:{name}"), format!("Back to {name}")),
        back("refresh", "All executors"),
    ];
    let Some(p) = rows
        .iter()
        .find(|r| r.worker.name == name)
        .and_then(|r| r.worker.profiles.iter().find(|p| p.id == id))
    else {
        return empty(
            room,
            "Profile details",
            "Profile no longer available",
            "Check the profiles currently advertised by this worker.",
            actions,
        );
    };
    let title = profile_name(p);
    report(
        room,
        &title[..title.floor_char_boundary(256)],
        vec![
            PanelSection::from_details(
                "Agent profile",
                vec![
                    PanelDetail::new("Worker", name),
                    PanelDetail::new("Model", &p.model),
                    PanelDetail::new("Profile ID", &p.id),
                ],
            ),
            PanelSection::new(
                format!("Tools ({})", p.tools.len()),
                if p.tools.is_empty() {
                    "No tools advertised".into()
                } else {
                    p.tools.join("\n")
                },
            ),
        ],
        actions,
    )
}
