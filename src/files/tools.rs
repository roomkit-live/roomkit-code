//! Track file changes and persist the workspace comparison through cancellation.
use super::{Change, Effect, Files, Snapshot};
use roomkit_ai::Tool;
use roomkit_tools_coding_agent::middleware::{self, FileObserver};
use roomkit_tools_fs::{PatchOperation, PatchResult};
use serde_json::Value;
use std::sync::Arc;
impl Files {
    pub fn wrap(self: &Arc<Self>, inner: Arc<dyn Tool>) -> Arc<dyn Tool> {
        middleware::with_file_observer(inner, self.clone())
    }
}
impl FileObserver for Files {
    type Pending = Comparison;
    async fn begin(self: Arc<Self>, room: String) -> Comparison {
        Comparison {
            before: Some(self.snapshot().await),
            files: self,
            room,
        }
    }
    async fn finish(&self, pending: Comparison) {
        pending.finish().await;
    }
    async fn observed(&self, room: &str, name: &str, data: &Value) {
        let (effects, read) = reported(name, data);
        if !effects.is_empty() || read.is_some() {
            self.observed(room, effects, read).await;
        }
    }
}
/// The comparison around one shell call. Cancelling the turn or a tool timeout
/// drops the call, possibly after the command changed files: the comparison
/// then still runs, in a task of its own.
pub struct Comparison {
    files: Arc<Files>,
    room: String,
    before: Option<Option<Snapshot>>,
}

impl Comparison {
    async fn finish(mut self) {
        if let Some(before) = self.before.take() {
            let room = std::mem::take(&mut self.room);
            let _ = self.files.compare_later(room, before).await;
        }
    }
}

impl Drop for Comparison {
    fn drop(&mut self) {
        if let Some(before) = self.before.take()
            && tokio::runtime::Handle::try_current().is_ok()
        {
            let room = std::mem::take(&mut self.room);
            drop(self.files.compare_later(room, before));
        }
    }
}

/// Effects a file tool reported, and the path it read. Previews and calls that
/// left a file unchanged report nothing.
pub(super) fn reported(name: &str, data: &Value) -> (Vec<Effect>, Option<String>) {
    let path = || data["path"].as_str().map(str::to_owned);
    let flag = |key: &str| data[key].as_bool() == Some(true);
    let effect = |path: String, change| Effect {
        path: if name == "make_directory" || data["kind"] == "directory" {
            format!("{path}/")
        } else {
            path
        },
        change,
        shell: false,
    };
    match name {
        "write" if flag("created") => (
            path()
                .map(|p| effect(p, Change::Created))
                .into_iter()
                .collect(),
            None,
        ),
        "write" | "edit" if flag("changed") => (
            path()
                .map(|p| effect(p, Change::Modified))
                .into_iter()
                .collect(),
            None,
        ),
        "patch" => {
            let Ok(result) = serde_json::from_value::<PatchResult>(data.clone()) else {
                return (Vec::new(), None);
            };
            let effects = result
                .applied
                .into_iter()
                .filter_map(|applied| {
                    let change = match applied.operation {
                        PatchOperation::Add => Change::Created,
                        PatchOperation::Update => Change::Modified,
                        PatchOperation::Delete => Change::Deleted,
                        // A move is reported as its add and delete effects.
                        PatchOperation::Move => return None,
                    };
                    Some(effect(applied.path, change))
                })
                .collect();
            (effects, None)
        }
        "move" | "copy" => {
            let (Some(from), Some(to)) = (data["source"].as_str(), data["destination"].as_str())
            else {
                return (Vec::new(), None);
            };
            let mut effects = Vec::new();
            if name == "move" {
                effects.push(effect(from.into(), Change::Deleted));
            }
            effects.push(effect(to.into(), Change::Created));
            (effects, None)
        }
        "make_directory" if flag("created") => (
            path()
                .map(|p| effect(p, Change::Created))
                .into_iter()
                .collect(),
            None,
        ),
        "trash" => (
            path()
                .map(|p| effect(p, Change::Deleted))
                .into_iter()
                .collect(),
            None,
        ),
        "read" => (Vec::new(), path()),
        _ => (Vec::new(), None),
    }
}
