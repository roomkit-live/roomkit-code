//! The agents a project can use: its own, and the global ones every project
//! shares. A global agent's provider, model, instructions and tools are shared;
//! its MCP servers and skills stay this project's choices, because servers are
//! configured per project and some skills only exist in one.
//!
//! Moves between the two files write the destination first: a failure in
//! between leaves the agent in both, and the project's copy wins.

use super::*;
use model::Extension;

/// Agents per file, and visible to one project.
pub(super) const MAX_AGENTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    /// Shared by every project.
    Global,
    /// This project only.
    Project,
}

impl Scope {
    pub(super) fn value(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

impl State {
    /// Where agent `id` is defined; the project's copy wins over a global one.
    pub(super) fn scope(&self, id: &str) -> Option<Scope> {
        if self.project.value.agents.contains_key(id) {
            Some(Scope::Project)
        } else if self.global.value.agents.contains_key(id) {
            Some(Scope::Global)
        } else {
            None
        }
    }

    /// Agent `id` as this project runs it: a project agent, or a global one with
    /// this project's MCP servers and skills.
    pub(super) fn agent(&self, id: &str) -> Option<Agent> {
        if let Some(agent) = self.project.value.agents.get(id) {
            return Some(agent.clone());
        }
        let mut agent = self.global.value.agents.get(id)?.clone();
        let extension = self.project.value.extensions.get(id).cloned();
        let extension = extension.unwrap_or_default();
        agent.skills = extension.skills;
        agent.mcp = extension.mcp;
        Some(agent)
    }

    /// Every agent this project can select with its scope, by ID.
    pub(super) fn agents(&self) -> Vec<(Agent, Scope)> {
        let mut ids: Vec<&String> = self
            .project
            .value
            .agents
            .keys()
            .chain(self.global.value.agents.keys())
            .collect();
        ids.sort();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| Some((self.agent(id)?, self.scope(id)?)))
            .collect()
    }

    /// The agent this project opens with: its own selection, otherwise the
    /// global agent used last, otherwise the first it can use, so a new
    /// project starts ready whenever an agent exists.
    pub(super) fn selected(&self) -> Option<String> {
        let own = self.project.value.selected.as_ref();
        let last = self.global.value.selected.as_ref();
        own.filter(|id| self.scope(id).is_some())
            .or_else(|| last.filter(|id| self.global.value.agents.contains_key(*id)))
            .cloned()
            .or_else(|| self.agents().into_iter().next().map(|(agent, _)| agent.id))
    }

    /// Save `agent` in `scope`, moving it out of the other one: the form's
    /// create, edit and move. A new global ID is first claimed in every project.
    pub(super) fn save_agent(&mut self, agent: Agent, scope: Scope) -> Result<(), String> {
        if self.runtime.is_remote(&agent.id) {
            return Err("This agent ID is reserved by --remote-worker".into());
        }
        let saved = self.write_agent(agent, scope);
        // Even a failed move may have written one file.
        self.refresh_roster();
        saved
    }

    fn write_agent(&mut self, agent: Agent, scope: Scope) -> Result<(), String> {
        if !self.global.is_current()? || !self.project.is_current()? {
            return Err("Profiles changed in another instance; reopen the form".into());
        }
        let id = agent.id.clone();
        match scope {
            Scope::Global => self.write_global(agent, true),
            Scope::Project => {
                let mut project = self.with_project_agent(agent)?;
                project.selected = Some(id.clone());
                if self.global.value.agents.contains_key(&id) {
                    let mut global = self.global.value.clone();
                    global.agents.remove(&id);
                    if global.selected.as_deref() == Some(id.as_str()) {
                        global.selected = None;
                    }
                    self.project.save_pair(project, &mut self.global, global)
                } else {
                    self.project.save(project)
                }
            }
        }
    }

    /// Save a change to agent `agent.id` where it is defined, touching no other
    /// file: effort, MCP servers and skills.
    pub(super) fn update_agent(&mut self, agent: Agent) -> Result<(), String> {
        let updated = match self.scope(&agent.id).ok_or("Unknown agent")? {
            Scope::Global => self.write_global(agent, false),
            Scope::Project => self
                .with_project_agent(agent)
                .and_then(|project| self.project.save(project)),
        };
        self.refresh_roster();
        updated
    }

    /// The shared definition in the global file, then this project's MCP
    /// servers and skills in its extension, replacing a project copy it moves.
    fn write_global(&mut self, agent: Agent, select: bool) -> Result<(), String> {
        let id = agent.id.clone();
        if !self.global.is_current()? || !self.project.is_current()? {
            return Err("Profiles changed in another instance; reopen the form".into());
        }
        let extension = Extension {
            skills: agent.skills.clone(),
            mcp: agent.mcp.clone(),
        };
        let shared = Agent {
            skills: Vec::new(),
            mcp: BTreeMap::new(),
            ..agent
        };
        let mut global = self.global.value.clone();
        if !global.agents.contains_key(&id) && global.agents.len() >= MAX_AGENTS {
            return Err("Maximum of 64 global agents reached".into());
        }
        let new_id = global.agents.insert(id.clone(), shared).is_none();
        let mut project = self.project.value.clone();
        let moving = project.agents.remove(&id).is_some();
        if select {
            global.selected = Some(id.clone());
            project.selected = Some(id.clone());
        }
        if extension == Extension::default() {
            project.extensions.remove(&id);
        } else {
            project.extensions.insert(id.clone(), extension);
        }
        if new_id {
            Document::check_size(&global)?;
            Document::check_size(&project)?;
            self.claim_global_id(&id)?;
        }
        if moving {
            self.global.save_pair(global, &mut self.project, project)
        } else {
            // Publish this project's tool restrictions before a new shared
            // definition can become visible to it.
            self.project.save_pair(project, &mut self.global, global)
        }
    }

    fn with_project_agent(&self, agent: Agent) -> Result<Project, String> {
        let id = agent.id.clone();
        let mut project = self.project.value.clone();
        if !project.agents.contains_key(&id) && project.agents.len() >= MAX_AGENTS {
            return Err("Maximum of 64 project agents reached".into());
        }
        project.extensions.remove(&id);
        project.agents.insert(id, agent);
        Ok(project)
    }

    /// Open agent `id` in this project, and remember a global one for new projects.
    pub(super) fn select_agent(&mut self, id: &str) -> Result<(), String> {
        let scope = self.scope(id).ok_or("Unknown agent")?;
        let mut project = self.project.value.clone();
        project.selected = Some(id.into());
        if scope == Scope::Global && self.global.value.selected.as_deref() != Some(id) {
            let mut global = self.global.value.clone();
            global.selected = Some(id.into());
            self.project.save_pair(project, &mut self.global, global)
        } else {
            self.project.save(project)
        }
    }

    /// Delete agent `id` where it is defined; a global one leaves every
    /// project. When this project opened with it, by its own selection or
    /// for want of one, it opens with `next`; else it keeps the agent it
    /// opens with, whichever the view shows.
    pub(super) fn remove_agent(&mut self, id: &str, next: Option<&str>) -> Result<(), String> {
        let removed = self.delete_agent(id, next);
        self.refresh_roster();
        removed
    }

    fn delete_agent(&mut self, id: &str, next: Option<&str>) -> Result<(), String> {
        let scope = self.scope(id).ok_or("Unknown agent")?;
        let opened_with = self.selected().as_deref() == Some(id);
        let mut project = self.project.value.clone();
        project.agents.remove(id);
        project.extensions.remove(id);
        if opened_with {
            project.selected = next.map(Into::into);
        }
        if scope == Scope::Global {
            let mut global = self.global.value.clone();
            global.agents.remove(id);
            if global.selected.as_deref() == Some(id) {
                global.selected = None;
            }
            self.global.save_pair(global, &mut self.project, project)
        } else {
            self.project.save(project)
        }
    }

    /// Refuse `id` as a new global agent when another project has its own
    /// agent with that ID: the form checks it before anything is attached.
    pub(super) fn check_global_id(&self, id: &str) -> Result<(), String> {
        refuse_shared(&self.other_projects()?, id)
    }

    /// Before `id` becomes a new global agent: check it again under the lease,
    /// and forget the MCP servers and skills projects kept for an earlier global
    /// agent of that ID. The paired write replaces this project’s own extension, so a
    /// failure after it resurrects none. The global file must be as this form
    /// saw it, or `id` may now be a live global agent whose choices are not stale.
    fn claim_global_id(&mut self, id: &str) -> Result<(), String> {
        if !self.global.is_current()? {
            return Err("Profiles changed in another instance; cancel and reopen the form".into());
        }
        let mut others = self.other_projects()?;
        refuse_shared(&others, id)?;
        for other in &mut others {
            if other.value.extensions.contains_key(id) {
                let mut value = other.value.clone();
                value.extensions.remove(id);
                other.save(value)?;
            }
        }
        Ok(())
    }

    /// IDs other projects' own agents use, for a new agent's default ID.
    pub(super) fn other_ids(&self) -> Vec<String> {
        self.other_projects()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|other| other.value.agents.into_keys())
            .collect()
    }

    /// Every other project's agent file, read under the caller's edit lease. An
    /// unreadable one refuses the change rather than missing a conflict.
    fn other_projects(&self) -> Result<Vec<Document<Project>>, String> {
        let current = self.project.path();
        let root = current
            .parent()
            .and_then(std::path::Path::parent)
            .ok_or("Invalid profile location")?;
        let mut documents = project_files(root)?;
        documents.retain(|document| document.path() != current);
        Ok(documents)
    }

    /// Reread both agent files before a form or a change.
    pub(super) fn reload_agents(&mut self) -> Result<(), String> {
        let project: Document<Project> = Document::load(self.project.path().to_owned())?;
        let global: Document<Project> = Document::load(self.global.path().to_owned())?;
        for doc in [&project, &global] {
            if doc.value.schema != PROJECT_SCHEMA {
                return Err("Unsupported profile file version".into());
            }
            startup::validate_project(&doc.value)?;
        }
        self.noting_changes(|state| {
            state.project = project;
            state.global = global;
            Ok(())
        })?;
        self.refresh_roster();
        Ok(())
    }
    pub(super) fn reload_providers(&mut self) -> Result<(), String> {
        let providers = Document::load(self.providers.path().to_owned())?;
        startup::validate_providers(&providers.value)?;
        self.noting_changes(|state| {
            state.providers = providers;
            Ok(())
        })
    }

    /// What each assembled agent is assembled from, as the files read now:
    /// its profile and its connection's.
    fn assembled_from(&self) -> BTreeMap<String, serde_json::Value> {
        let read = |id: &String| {
            let agent = self.agent(id);
            let connections = &self.providers.value.profiles;
            let connection = agent.as_ref().and_then(|a| connections.get(&a.provider));
            (id.clone(), serde_json::json!([agent, connection]))
        };
        self.runtime.inventory.keys().map(read).collect()
    }

    /// Rereads files with `reread`, and notes the assembled agents whose
    /// profile or connection the reread changed: what this instance writes
    /// it holds already, so another one wrote them.
    fn noting_changes(
        &mut self,
        reread: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let before = self.assembled_from();
        let reread = reread(self);
        let after = self.assembled_from();
        let changed = before
            .into_iter()
            .filter(|(id, from)| after.get(id) != Some(from));
        self.runtime.outdated.extend(changed.map(|(id, _)| id));
        reread
    }
}

/// Every project's agent file under `root`, the directory that holds one
/// directory per project. The one walk of the projects: a change that must
/// hold for all of them, sharing an agent's ID or deleting a connection,
/// reads them the same way. A project directory that is a symlink, a file
/// that does not read or one of an unsupported version refuses the change
/// rather than let it miss a conflict; a project without agents is left out.
pub(super) fn project_files(root: &std::path::Path) -> Result<Vec<Document<Project>>, String> {
    // Read under the profiles' lock, which an async task holds: one file
    // per project, off the runtime's thread.
    crate::sync::blocking(|| read_project_files(root))
}

fn read_project_files(root: &std::path::Path) -> Result<Vec<Document<Project>>, String> {
    let entries = std::fs::read_dir(root).map_err(|_| "Cannot inspect project profiles")?;
    let mut documents = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| "Cannot inspect project profiles")?;
        let kind = entry
            .file_type()
            .map_err(|_| "Cannot inspect project profiles")?;
        if kind.is_symlink() {
            return Err(format!(
                "{} is a symlink; its profiles cannot be checked",
                entry.path().display()
            ));
        }
        let path = entry.path().join("agents.json");
        if !kind.is_dir() || !path.exists() {
            continue;
        }
        let document = Document::<Project>::load(path.clone())
            .map_err(|_| format!("Cannot read {}; repair it first", path.display()))?;
        if !matches!(document.value.schema, 4 | 5 | PROJECT_SCHEMA) {
            return Err(format!("{} has an unsupported version", path.display()));
        }
        documents.push(document);
    }
    Ok(documents)
}

fn refuse_shared(others: &[Document<Project>], id: &str) -> Result<(), String> {
    if others
        .iter()
        .any(|other| other.value.agents.contains_key(id))
    {
        return Err(
            "Another project has its own agent with this ID; choose another ID to share it".into(),
        );
    }
    Ok(())
}
