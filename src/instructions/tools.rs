use super::*;
use crate::resolve::slashed;
use roomkit_ai::Tool;
use roomkit_tools_coding_agent::middleware::{self, WorkspaceInstructions};

impl Instructions {
    pub fn wrap(self: &Arc<Self>, inner: Arc<dyn Tool>) -> Arc<dyn Tool> {
        middleware::with_instructions(inner, self.clone())
    }
}
impl Instructions {
    /// `target` as the scopes are looked up: relative to the workspace. The
    /// file tools take an absolute path inside the workspace too, which was
    /// refused here as not a project path, and the model was warned of a
    /// problem its call did not have.
    pub(super) fn in_workspace(&self, target: &str) -> String {
        let path = Path::new(target);
        if !path.is_absolute() {
            return target.to_owned();
        }
        match path.strip_prefix(&self.workspace) {
            Ok(inside) if inside.as_os_str().is_empty() => ".".to_owned(),
            Ok(inside) => slashed(inside),
            Err(_) => target.to_owned(),
        }
    }
}

impl WorkspaceInstructions for Instructions {
    fn in_workspace(&self, target: &str) -> String {
        self.in_workspace(target)
    }
    async fn rules(&self, room: &str, agent: &str, targets: Vec<String>) -> Option<String> {
        // External grants do not make another project's instruction files authoritative.
        let targets: Vec<_> = targets
            .into_iter()
            .filter(|p| !Path::new(p).is_absolute())
            .collect();
        if targets.is_empty() {
            return None;
        }
        let report = self.load(targets, false).await;
        if (report.checked_scopes.is_empty() && report.problems.is_empty())
            || !self.emit(room, agent, &report)
        {
            return None;
        }
        self.keep(room, agent).await;
        Some(report.scoped())
    }
}
