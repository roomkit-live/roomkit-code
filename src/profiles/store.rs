//! Coordinate edits that span several profile documents.
mod catalog;
mod startup;

use super::{
    mcp,
    model::{Agent, Project, Provider, Providers},
};
use crate::storage::{FileLease, document::Document};
pub(super) use catalog::Scope;
use std::path::Path;

/// The shared providers and global agents, and this project's agents and MCP servers.
pub(super) struct ProfileStore {
    mcp: Document<mcp::Servers>,
    providers: Document<Providers>,
    project: Document<Project>,
    global: Document<Project>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Revisions {
    providers: Option<Vec<u8>>,
    project: Option<Vec<u8>>,
    global: Option<Vec<u8>>,
}

impl Revisions {
    pub(super) fn agents_changed(&self, store: &ProfileStore) -> bool {
        self.project != store.project.revision() || self.global != store.global.revision()
    }

    pub(super) fn providers_changed(&self, store: &ProfileStore) -> bool {
        self.providers != store.providers.revision()
    }
}

impl ProfileStore {
    /// Serialize mutations spanning files across independent application instances.
    pub(super) fn edit_lease(&self) -> Result<FileLease, String> {
        profile_edit_lease(self.providers.path())
    }

    pub(super) fn revisions(&self, global: bool) -> Revisions {
        Revisions {
            providers: self.providers.revision(),
            project: self.project.revision(),
            global: if global { self.global.revision() } else { None },
        }
    }

    pub(super) fn providers(&self) -> &Providers {
        &self.providers.value
    }

    pub(super) fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.value.profiles.get(id)
    }

    /// The name of the connection `agent` runs on, its identity without one.
    pub(super) fn provider_label<'a>(&'a self, agent: &'a Agent) -> &'a str {
        self.provider(&agent.provider)
            .map_or(agent.provider.as_str(), |provider| provider.label.as_str())
    }

    pub(super) fn uses_llama_cpp(&self, profile: &Agent) -> bool {
        self.provider(&profile.provider)
            .is_some_and(|p| p.kind == crate::providers::ProviderKind::LlamaCpp)
    }

    pub(super) fn servers(&self) -> &mcp::Servers {
        &self.mcp.value
    }

    pub(super) fn reload_servers(&mut self) -> Result<(), String> {
        self.mcp.reload()?;
        self.mcp.value.validate()
    }

    pub(super) fn save_provider(&mut self, provider: Provider) -> Result<(), String> {
        provider.validate()?;
        provider.check_credential_transport()?;
        if !self.providers.value.profiles.contains_key(&provider.id) {
            self.providers.value.check_room()?;
        }
        let mut updated = self.providers.value.clone();
        updated.profiles.insert(provider.id.clone(), provider);
        self.providers.save(updated)
    }

    pub(super) fn save_server(&mut self, server: mcp::Server) -> Result<(), String> {
        server.check_credential_transport()?;
        let mut config = self.mcp.value.clone();
        config.servers.insert(server.id.clone(), server);
        config.validate()?;
        self.mcp.save(config)
    }

    pub(super) fn remove_server(&mut self, id: &str) -> Result<(), String> {
        if self
            .agents()
            .iter()
            .any(|(a, _)| a.mcp.get(id).is_some_and(|names| !names.is_empty()))
        {
            return Err("This server is still selected by an agent".into());
        }
        // Empty entries remember an explicit disabled selection while a server
        // exists. Remove those markers along with its configuration, for project
        // agents and for this project's choices of global agents.
        let mut project = self.project.value.clone();
        let mut changed = false;
        for agent in project.agents.values_mut() {
            changed |= agent.mcp.remove(id).is_some();
        }
        for extension in project.extensions.values_mut() {
            changed |= extension.mcp.remove(id).is_some();
        }
        if !self.project.is_current()? || !self.mcp.is_current()? {
            return Err("MCP settings changed; reopen the confirmation".into());
        }
        let mut config = self.mcp.value.clone();
        config.servers.remove(id);
        // Clear the grant before the tool namespace can be reused for a new server.
        mcp::forget_login(
            self.mcp
                .path()
                .parent()
                .ok_or("Missing project directory")?,
            id,
        )?;
        if changed {
            self.mcp.save_pair(config, &mut self.project, project)?;
        } else {
            self.mcp.save(config)?;
        }
        Ok(())
    }

    pub(super) fn project_path(&self) -> &Path {
        self.project.path()
    }

    pub(super) fn remove_provider(&mut self, id: &str) -> Result<(), String> {
        self.check_provider_references(id)?;
        let mut providers = self.providers.value.clone();
        providers.profiles.remove(id).ok_or("Unknown provider")?;
        self.providers.save(providers)
    }

    fn projects_root(&self) -> Result<&Path, String> {
        self.project
            .path()
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| "Invalid profile location".into())
    }

    /// Recheck every project under the shared edit lease at confirmation time.
    /// An unknown/corrupt profile file prevents deletion rather than orphaning it.
    pub(super) fn check_provider_references(&self, id: &str) -> Result<(), String> {
        // Global agents are shared by every project; state.reload_agents()
        // reread them under this lease.
        let mut references: Vec<String> = self
            .global
            .value
            .agents
            .values()
            .filter(|agent| agent.provider == id)
            .map(|agent| format!("{} ({}), a global agent", agent.label, agent.id))
            .collect();
        let voice = Document::<super::voice::Settings>::load(
            self.providers.path().with_file_name("voice.json"),
        )?;
        references.extend(
            voice
                .value
                .agents
                .iter()
                .filter(|(_, agent)| agent.connection.as_deref() == Some(id))
                .map(|(id, agent)| format!("{} ({id}), a voice agent", agent.name)),
        );
        let projects = catalog::project_files(&self.providers.path().with_file_name("projects"))
            .map_err(|error| format!("{error}; this provider's references cannot be verified"))?;
        for project in &projects {
            let location = if project.path() == self.project.path() {
                "this project".to_owned()
            } else {
                let directory = project.path().parent().and_then(|path| path.file_name());
                let name = directory
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_default();
                format!("project {}", name.chars().take(12).collect::<String>())
            };
            for agent in project
                .value
                .agents
                .values()
                .filter(|agent| agent.provider == id)
            {
                references.push(format!("{} ({}) in {location}", agent.label, agent.id));
            }
        }
        if !references.is_empty() {
            references.sort();
            let count = references.len();
            references.truncate(8);
            return Err(format!(
                "Provider is used by {count} agent(s): {}. Change their provider or delete those agents first.",
                references.join("; ")
            ));
        }
        Ok(())
    }
}

pub(crate) fn profile_edit_lease(document: &Path) -> Result<FileLease, String> {
    FileLease::exclusive(edit_file(&document.with_file_name("profiles.lock"))?)
        .map_err(|_| "Profiles are being edited elsewhere; retry shortly".into())
}

async fn load_lease(root: &Path) -> Result<FileLease, String> {
    FileLease::exclusive_async(edit_file(&root.join("profiles.lock"))?)
        .await
        .map_err(|_| "Profiles are being edited elsewhere; retry shortly".into())
}

fn edit_file(path: &Path) -> Result<std::fs::File, String> {
    crate::storage::private_file(path).map_err(|_| "Cannot open profile edit lock".into())
}

pub(super) fn other_local_models(
    projects: &Path,
    current: &Path,
    providers: &std::collections::BTreeSet<String>,
) -> Result<Vec<String>, String> {
    Ok(catalog::project_files(projects)?
        .into_iter()
        .filter(|document| document.path() != current)
        .flat_map(|document| document.value.agents.into_values())
        .filter(|agent| providers.contains(&agent.provider))
        .map(|agent| agent.model)
        .collect())
}

/// Read the current shared connections, including edits from another terminal.
pub(crate) fn voice_connections(
    state_dir: &Path,
) -> Result<std::collections::BTreeMap<String, Provider>, String> {
    let providers = Document::<Providers>::load(state_dir.join("connections.json"))?.value;
    startup::validate_providers(&providers)?;
    Ok(providers.profiles)
}
