//! Desktop connections belong to the host. Each grant belongs to one agent in one room.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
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

type Tickets = BTreeMap<(Scope, String), (String, u64, std::time::Instant)>;

#[derive(Clone, Default)]
struct Selection {
    generation: u64,
    windows: BTreeSet<String>,
    target: Option<Target>,
}
impl Selection {
    fn set(&mut self, target: Option<Target>) {
        self.generation += 1;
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

pub(crate) struct Machines {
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

    fn select(&self, scope: Scope, target: Option<Target>) {
        lock(&self.grants).entry(scope).or_default().set(target);
    }

    fn driver_for_call(&self, window: Option<&str>) -> Result<(DesktopDriver, Scope, u64), String> {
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
        let (id, generation, _) = lock(&self.tickets)
            .remove(&(scope.clone(), caller.tool_call_id.clone()))
            .ok_or("Desktop access requires approval for this call.")?;
        let selection = self.selection(&scope);
        let target = selection
            .target
            .filter(|t| selection.generation == generation && t.id == id)
            .ok_or("The desktop selection changed. Request access again.")?;
        self.valid(&target)?;
        if window.is_some_and(|id| !selection.windows.contains(id)) {
            return Err("List or inspect the window on the currently selected machine before sending input.".into());
        }
        Ok((target.driver, scope, generation))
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
            let (driver, _, _) = self
                .driver_for_call(Some(&input.window_id))
                .map_err(ToolError::AccessRefused)?;
            driver.act(input, cancel).await
        })
    }

    fn list_windows<'a>(
        &'a self,
        input: ComputerListWindowsInput,
        cancel: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerListWindowsResult> {
        Box::pin(async move {
            let (driver, scope, generation) = self
                .driver_for_call(None)
                .map_err(ToolError::AccessRefused)?;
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
            let (driver, scope, generation) = self
                .driver_for_call(None)
                .map_err(ToolError::AccessRefused)?;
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
