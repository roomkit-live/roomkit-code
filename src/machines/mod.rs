//! Desktop connections belong to the host. Each grant belongs to one agent in one room.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

use crate::{computer::DesktopDriver, config::Settings, storage::document::Document, sync::lock};
use roomkit_tools_computer_use::{
    ComputerActInput, ComputerActResult, ComputerBackend, ComputerFuture,
    ComputerInspectWindowInput, ComputerInspectWindowResult, ComputerListWindowsInput,
    ComputerListWindowsResult,
};
use roomkit_tools_core::ToolError;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

mod access;
pub(crate) use access::PICK;
mod panel;

struct Ticket {
    scope: Scope,
    target: String,
    queue_key: String,
    policy: crate::permissions::Policy,
    generation: uuid::Uuid,
    created: std::time::Instant,
}
type Tickets = BTreeMap<(Scope, String), Ticket>;

#[derive(Clone, Default)]
struct Selection {
    generation: uuid::Uuid,
    windows: BTreeSet<String>,
    target: Option<Target>,
}
impl Selection {
    fn set(&mut self, target: Option<Target>) {
        self.generation = uuid::Uuid::new_v4();
        self.windows.clear();
        self.target = target;
    }
}
type Scope = (String, String);
type Catalog = BTreeMap<String, Connection>;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "backend", rename_all = "snake_case", deny_unknown_fields)]
enum Connection {
    CuaSpace {
        label: String,
        space: String,
    },
    CuaLauncher {
        label: String,
        command: String,
        args: Vec<String>,
    },
}

impl Connection {
    fn label(&self) -> &str {
        match self {
            Self::CuaSpace { label, .. } | Self::CuaLauncher { label, .. } => label,
        }
    }

    fn driver(&self) -> Result<DesktopDriver, String> {
        let label = self.label();
        if label.trim().is_empty()
            || label.len() > 64
            || label
                .chars()
                .any(|c| c.is_control() || crate::sessions::names::reorders(c))
        {
            return Err("Use a machine name of 1 to 64 bytes on one line.".into());
        }
        match self {
            Self::CuaSpace { space, .. } => DesktopDriver::space(space),
            Self::CuaLauncher { command, args, .. } => {
                if command.trim().is_empty()
                    || command.len() > 4096
                    || command.contains('\0')
                    || args.len() > 64
                    || args.iter().any(|v| v.len() > 8192 || v.contains('\0'))
                {
                    return Err(
                        "Enter a launcher and up to 64 arguments without NUL characters.".into(),
                    );
                }
                Ok(DesktopDriver::new(command.clone(), args.clone()))
            }
        }
    }
}

#[derive(Clone)]
struct Target {
    id: String,
    label: String,
    driver: DesktopDriver,
    saved: Option<Connection>,
}

impl Target {
    fn connection(id: String, spec: &Connection, saved: bool) -> Result<Self, String> {
        Ok(Self {
            id,
            label: spec.label().into(),
            driver: spec.driver()?,
            saved: saved.then(|| spec.clone()),
        })
    }
}

/// The approval prompt can choose a different machine on every call. Share
/// a queue only after that choice, across all agents served by this host.
#[derive(Default)]
struct Queues(Mutex<BTreeMap<String, Weak<tokio::sync::Mutex<()>>>>);

impl Queues {
    async fn enter(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, ToolError> {
        let queue = {
            let mut queues = lock(&self.0);
            queues.retain(|_, q| q.strong_count() > 0);
            let weak = queues.entry(id.to_owned()).or_default();
            weak.upgrade().unwrap_or_else(|| {
                let queue = Arc::default();
                *weak = Arc::downgrade(&queue);
                queue
            })
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ToolError::Cancelled),
            guard = queue.lock_owned() => Ok(guard),
        }
    }
}

pub(crate) struct Machines {
    queues: Queues,
    path: PathBuf,
    pub(crate) launch: DesktopDriver,
    unattended: bool,
    grants: Mutex<BTreeMap<Scope, Selection>>,
    tickets: Mutex<Tickets>,
    forms: Mutex<BTreeMap<Scope, String>>,
}

impl Machines {
    pub(crate) fn new(settings: &Settings) -> Self {
        Self {
            queues: Queues::default(),
            path: settings.state_dir.join("machines.json"),
            launch: settings.computer.clone(),
            unattended: settings.unattended || settings.serve_pool.is_some(),
            grants: Mutex::default(),
            tickets: Mutex::default(),
            forms: Mutex::default(),
        }
    }

    fn document(&self) -> Result<Document<Catalog>, String> {
        Document::load(self.path.clone())
    }

    fn launch_target(&self) -> Target {
        Target {
            id: "launch".into(),
            label: if self.launch.explicit {
                "Configured desktop"
            } else {
                "This computer"
            }
            .into(),
            driver: if self.launch.explicit {
                self.launch.clone()
            } else {
                DesktopDriver::default()
            },
            saved: None,
        }
    }

    fn targets(&self) -> Result<Vec<Target>, String> {
        let mut targets = Vec::new();
        let local = self.launch_target();
        if self.launch.explicit || local.driver.is_available() {
            targets.push(local);
        }
        for (id, spec) in self.document()?.value {
            targets.push(Target::connection(id, &spec, true)?);
        }
        targets.sort_by(|left, right| left.label.cmp(&right.label));
        Ok(targets)
    }

    fn valid(&self, target: &Target) -> Result<(), String> {
        if let Some(spec) = &target.saved
            && self.document()?.value.get(&target.id) != Some(spec)
        {
            return Err(
                "This machine was changed or removed. Choose the desktop again in /machines."
                    .into(),
            );
        }
        Ok(())
    }

    fn selection(&self, scope: &Scope) -> Selection {
        lock(&self.grants).get(scope).cloned().unwrap_or_default()
    }

    pub(crate) fn forget(&self, matches: impl Fn(&Scope) -> bool) {
        let mut grants = lock(&self.grants);
        grants.retain(|scope, _| !matches(scope));
        lock(&self.tickets).retain(|(call, _), ticket| !matches(call) && !matches(&ticket.scope));
        lock(&self.forms).retain(|scope, _| !matches(scope));
    }

    fn select(&self, scope: Scope, target: Option<Target>) {
        lock(&self.grants).entry(scope).or_default().set(target);
    }

    fn take_ticket(&self) -> Result<Ticket, String> {
        let caller =
            roomkit_ai::current_tool_call().ok_or("Desktop access needs a conversation.")?;
        let scope = (
            caller
                .room_id
                .as_ref()
                .ok_or("Missing desktop room.")?
                .to_string(),
            caller
                .channel_id
                .as_ref()
                .ok_or("Missing desktop agent.")?
                .to_string(),
        );
        lock(&self.tickets)
            .remove(&(scope, caller.tool_call_id.clone()))
            .ok_or_else(|| "Desktop access requires approval for this call.".into())
    }

    async fn driver_for_call(
        &self,
        window: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<
        (
            DesktopDriver,
            Scope,
            uuid::Uuid,
            tokio::sync::OwnedMutexGuard<()>,
        ),
        ToolError,
    > {
        let ticket = self.take_ticket().map_err(ToolError::AccessRefused)?;
        let guard = self.queues.enter(&ticket.queue_key, cancel).await?;
        if ticket.created.elapsed() >= crate::timeouts::APPROVAL {
            return Err(ToolError::AccessRefused(
                "Desktop approval expired. Request access again.".into(),
            ));
        }
        let driver = self
            .approved_driver(&ticket, window)
            .map_err(ToolError::AccessRefused)?;
        Ok((driver, ticket.scope, ticket.generation, guard))
    }

    fn approved_driver(
        &self,
        ticket: &Ticket,
        window: Option<&str>,
    ) -> Result<DesktopDriver, String> {
        if window.is_some() && ticket.policy.mode(&ticket.scope.0) == crate::permissions::Mode::Plan
        {
            return Err("The conversation entered Plan mode. Desktop input was declined.".into());
        }
        let selection = self.selection(&ticket.scope);
        let target = selection
            .target
            .filter(|t| selection.generation == ticket.generation && t.id == ticket.target)
            .ok_or("The desktop selection changed. Request access again.")?;
        self.valid(&target)?;
        if window.is_some_and(|id| !selection.windows.contains(id)) {
            return Err("List or inspect the window on the currently selected machine before sending input.".into());
        }
        Ok(target.driver)
    }
}

pub(crate) async fn check_saved(state_dir: &std::path::Path, name: &str) -> crate::Result<()> {
    let catalog = Document::<Catalog>::load(state_dir.join("machines.json"))?;
    let mut matches = catalog
        .value
        .iter()
        .filter(|(id, spec)| id.as_str() == name || spec.label() == name);
    let (_, spec) = matches
        .next()
        .ok_or("Unknown machine. Open /machines to add or test a desktop.")?;
    if matches.next().is_some() {
        return Err("Several machines have that name. Select one in /machines.".into());
    }
    spec.driver()?.check().await
}

impl std::fmt::Debug for Machines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Machines").finish_non_exhaustive()
    }
}

impl ComputerBackend for Machines {
    fn act<'a>(
        &'a self,
        input: ComputerActInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerActResult> {
        Box::pin(async move {
            let (driver, _, _, _guard) =
                self.driver_for_call(Some(&input.window_id), cancel).await?;
            driver.act(input, cancel).await
        })
    }

    fn list_windows<'a>(
        &'a self,
        input: ComputerListWindowsInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerListWindowsResult> {
        Box::pin(async move {
            let (driver, scope, generation, _guard) = self.driver_for_call(None, cancel).await?;
            let output = driver.list_windows(input, cancel).await?;
            if let Some(selection) = lock(&self.grants).get_mut(&scope)
                && selection.generation == generation
            {
                selection.windows = output
                    .data
                    .windows
                    .iter()
                    .map(|w| w.window_id.clone())
                    .collect();
            }
            Ok(output)
        })
    }

    fn inspect_window<'a>(
        &'a self,
        input: ComputerInspectWindowInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerInspectWindowResult> {
        Box::pin(async move {
            let (driver, scope, generation, _guard) = self.driver_for_call(None, cancel).await?;
            let output = driver.inspect_window(input, cancel).await?;
            if let Some(selection) = lock(&self.grants).get_mut(&scope)
                && selection.generation == generation
            {
                if selection.windows.len() >= 256
                    && !selection.windows.contains(&output.data.window_id)
                {
                    selection.windows.clear();
                }
                selection.windows.insert(output.data.window_id.clone());
            }
            Ok(output)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[expect(
        clippy::unwrap_used,
        reason = "queue admission is required by the test"
    )]
    async fn desktop_queues_are_shared_per_target_and_cancellable() {
        let queues = Queues::default();
        let cancel = CancellationToken::new();
        let machine = DesktopDriver::space("one").unwrap();
        let alias = DesktopDriver::space("one").unwrap();
        let first = queues.enter(&machine.queue_key, &cancel).await.unwrap();
        let waiting = queues.enter(&alias.queue_key, &cancel);
        tokio::pin!(waiting);
        assert!(futures_util::poll!(&mut waiting).is_pending());
        let _other = queues.enter("two", &cancel).await.unwrap();
        cancel.cancel();
        assert!(matches!(waiting.await, Err(ToolError::Cancelled)));
        drop(first);
        assert!(
            queues
                .enter(&alias.queue_key, &CancellationToken::new())
                .await
                .is_ok()
        );
    }
}
