//! `/tasks`: the tasks a conversation's agents handed over, the task each one
//! was given and how it stands, its conversation as text, refreshed each
//! second while it runs, and a control to stop it. The
//! sidebar lists the same tasks, and the background status counts those that
//! run beside the processes. A view sees only its conversation's tasks, and
//! those their workers handed on. What they show is `render`'s.

use std::sync::Mutex;
use std::time::Duration;

use roomkit::{CancelTaskOptions, RoomKit};
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::{Event, SidebarSection};
use roomkit_tui_engine::{CommandResult, SessionConfig};

use super::{Outcome, Task, Tasks, render};
use crate::sessions::{self, Sessions};

use crate::panel_action::Verb;

/// The tasks panel's own verbs: stops the shown task, and `room:<id>`
/// opens a task's conversation.
pub(super) const STOP: &str = "stop";
pub(super) const ROOM: &str = "room:";

/// The command that opens the panel.
pub(crate) const COMMAND: &str = "tasks";

/// How often the panel is refreshed while it follows a task that runs.
const FOLLOW: Duration = Duration::from_secs(1);

/// How often the sidebar counts a running task's seconds.
const COUNT: Duration = Duration::from_secs(2);

/// The panel a view opened: one at a time, as the processes'.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Open {
    /// Fresh at each action, so a late refresh or a double press cannot act
    /// on what a previous one showed.
    pub(super) id: String,
    pub(super) room: String,
    pub(super) agent: String,
    /// The task shown, else the list.
    pub(super) selected: Option<String>,
}

/// The open panel, if any.
#[derive(Default)]
pub(crate) struct Panel(Mutex<Option<Open>>);

impl Panel {
    fn get(&self) -> Option<Open> {
        crate::sync::lock(&self.0).clone()
    }

    fn set(&self, open: Option<Open>) {
        *crate::sync::lock(&self.0) = open;
    }

    /// Forgets the open panel: a view attached shows none, and the terminal
    /// drops one without saying so.
    pub(crate) fn close(&self) {
        self.set(None);
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.get().is_some()
    }
}

fn shown_in(open: &Open, current: &SessionConfig) -> bool {
    open.room == current.room.as_str() && open.agent == current.agent.as_str()
}

/// `/tasks [task-id]`, `/tasks next`, `/tasks previous` and `/tasks open
/// <room>`, which move between the conversation and its tasks' rooms, and
/// the panel's own actions `<panel>:<action>`.
pub(crate) async fn handle(
    sessions: &Sessions,
    current: &SessionConfig,
    arguments: &str,
) -> Result<CommandResult, String> {
    let (kit, tasks) = (&sessions.kit, &*sessions.profiles.resources.tasks);
    let room = current.room.as_str();
    if let Some(target) = arguments.strip_prefix("open ") {
        return sessions::task_rooms::open(sessions, current, target).await;
    }
    if let Some(forward) = cycle_direction(arguments) {
        return sessions::task_rooms::cycle(sessions, current, forward).await;
    }
    if let Some(id) = room_action(tasks, current, arguments) {
        let task = tasks
            .find(room, &id)
            .ok_or("This conversation has no such task")?;
        tasks.panel.close();
        return sessions::task_rooms::open_task(sessions, current, &task).await;
    }
    let Some(mut open) = requested(kit, tasks, current, arguments).await? else {
        tasks.panel.close();
        return Ok(CommandResult::Events(Vec::new()));
    };
    if sessions.profiles.gui
        && let Some(id) = &open.selected
    {
        let task = tasks
            .find(room, id)
            .ok_or("This conversation has no such task")?;
        let next = sessions::task_rooms::open_task(sessions, current, &task).await?;
        tasks.panel.close();
        return Ok(next);
    }
    open.id = uuid::Uuid::new_v4().to_string();
    let spec = render::panel(kit, &sessions.profiles, &open, current.organization.clone()).await;
    tasks.panel.set(Some(open));
    Ok(CommandResult::Events(vec![Event::Panel {
        conversation: room.into(),
        panel: spec,
    }]))
}

/// The panel `/tasks` asks for with `arguments`: what it opens, or what the
/// panel's own action leaves; none once it is dismissed.
async fn requested(
    kit: &RoomKit<SqliteStore>,
    tasks: &Tasks,
    current: &SessionConfig,
    arguments: &str,
) -> Result<Option<Open>, String> {
    let room = current.room.as_str();
    let Some((id, verb)) = crate::panel_action::addressed(arguments) else {
        let selected = (!arguments.is_empty()).then(|| arguments.to_owned());
        if let Some(id) = &selected
            && tasks.find(room, id).is_none()
        {
            return Err("This conversation has no such task".into());
        }
        return Ok(Some(Open {
            id: String::new(),
            room: room.to_owned(),
            agent: current.agent.to_string(),
            selected,
        }));
    };
    let open = tasks
        .panel
        .get()
        .filter(|open| open.id == id && shown_in(open, current))
        .ok_or("This task action belongs to an older view")?;
    act(kit, tasks, current, open, verb).await
}

fn cycle_direction(arguments: &str) -> Option<bool> {
    match arguments {
        "next" => Some(true),
        "previous" => Some(false),
        _ => None,
    }
}

/// The task whose room the panel's action `<panel>:room:<id>` opens.
fn room_action(tasks: &Tasks, current: &SessionConfig, arguments: &str) -> Option<String> {
    let (id, verb) = crate::panel_action::addressed(arguments)?;
    let Verb::Own(action) = verb else {
        return None;
    };
    let task = action.strip_prefix(ROOM)?;
    let open = tasks.panel.get().filter(|open| open.id == id)?;
    shown_in(&open, current).then(|| task.to_owned())
}

/// What `action` leaves the panel showing, or none once it is dismissed.
async fn act(
    kit: &RoomKit<SqliteStore>,
    tasks: &Tasks,
    current: &SessionConfig,
    mut open: Open,
    verb: Verb<'_>,
) -> Result<Option<Open>, String> {
    let room = current.room.as_str();
    match verb {
        Verb::Dismiss => return Ok(None),
        Verb::List => open.selected = None,
        Verb::Own(STOP) => {
            let task = open
                .selected
                .as_deref()
                .and_then(|id| tasks.find(room, id))
                .ok_or("This conversation has no such task")?;
            stop(kit, tasks, current, task).await?;
        }
        Verb::Own(_) => return Err("Unknown task action".into()),
        Verb::Open(id) => {
            if tasks.find(room, id).is_none() {
                return Err("This conversation has no such task".into());
            }
            open.selected = Some(id.to_owned());
        }
    }
    Ok(Some(open))
}

/// Cancels `task`, which the engine ends cancelled: its worker stops, and
/// the agent that handed it over is told.
pub(crate) async fn stop(
    kit: &RoomKit<SqliteStore>,
    tasks: &Tasks,
    current: &SessionConfig,
    task: Task,
) -> Result<(), String> {
    let options = CancelTaskOptions {
        organization_id: current.organization.clone(),
    };
    if !task.running() || !kit.cancel_task(&task.id, options).await {
        return Err("This task already ended".into());
    }
    // The engine's hook records the end too, but runs apart: the panel shows
    // the task stopped at once.
    let took = task.started.elapsed();
    tasks.ended(Task {
        ended: Some((took, Outcome::Cancelled)),
        ..task
    });
    Ok(())
}

/// What a view's live events show of its conversation's tasks.
pub(crate) struct Live {
    /// The open panel as it stands now.
    pub(crate) panel: Option<Event>,
    pub(crate) section: SidebarSection,
    pub(crate) has_tasks: bool,
    /// What the conversation's tasks cost, which the view adds to its own.
    pub(crate) cost: Event,
    /// How soon the view needs them again, if it does.
    pub(crate) poll: Option<Duration>,
}

pub(crate) async fn live(
    kit: &RoomKit<SqliteStore>,
    profiles: &crate::profiles::Profiles,
    tasks: &Tasks,
    current: &SessionConfig,
) -> Live {
    let room = current.room.as_str();
    super::spending::read(kit, profiles, tasks, current).await;
    let related = related_cost(kit, profiles, tasks, current).await;
    let update = update(kit, profiles, current).await;
    let follows = update.as_ref().is_some_and(|(_, follows)| *follows);
    let family = tasks.family(room);
    let counting = family.iter().any(|(_, task)| task.running());
    Live {
        panel: update.map(|(event, _)| event),
        has_tasks: !family.is_empty(),
        section: render::sidebar(
            tasks,
            room,
            profiles.gui,
            profiles.executors.active().as_deref(),
        ),
        cost: Event::RelatedCostUpdated {
            conversation: room.into(),
            cost: related,
        },
        poll: poll(follows, counting),
    }
}

/// What the view adds to the cost of the room it shows to get the
/// conversation's total.
async fn related_cost(
    kit: &RoomKit<SqliteStore>,
    profiles: &crate::profiles::Profiles,
    tasks: &Tasks,
    current: &SessionConfig,
) -> Option<roomkit_tui::protocol::ConversationCost> {
    let root = tasks.root_of(current.room.as_str());
    if root == current.room.as_str() {
        return super::spending::related(tasks, current);
    }
    super::spending::around_task(kit, profiles, tasks, current, &root).await
}

/// Each second while the panel follows a task that runs, every two while the
/// sidebar counts one's seconds, else never.
fn poll(follows: bool, counting: bool) -> Option<Duration> {
    if follows {
        return Some(FOLLOW);
    }
    counting.then_some(COUNT)
}

/// The open panel as it stands now, for `current`'s view if it has it open,
/// and whether it follows a task that runs.
async fn update(
    kit: &RoomKit<SqliteStore>,
    profiles: &crate::profiles::Profiles,
    current: &SessionConfig,
) -> Option<(Event, bool)> {
    let tasks = &profiles.resources.tasks;
    let open = tasks.panel.get().filter(|open| shown_in(open, current))?;
    let follows = open
        .selected
        .as_deref()
        .and_then(|id| tasks.find(&open.room, id))
        .is_some_and(|task| task.running());
    let organization = current.organization.clone();
    let event = Event::PanelUpdated {
        conversation: current.room.as_str().into(),
        panel: render::panel(kit, profiles, &open, organization).await,
    };
    Some((event, follows))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel follows a running task each second; the sidebar counts one's
    /// seconds every two; nothing polls without a task that runs.
    #[test]
    fn the_view_is_polled_only_while_a_task_runs() {
        assert_eq!(poll(true, true), Some(FOLLOW));
        assert_eq!(poll(false, true), Some(COUNT));
        assert_eq!(poll(false, false), None);
    }
}
