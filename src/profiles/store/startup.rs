//! The profile files a project opens with: read under the load lease,
//! validated, migrated to the current schema, and given a first agent when a
//! configured connection starts a new project.

use super::{ProfileStore, catalog, load_lease};
use crate::tool_catalog::DEFAULT_TOOL_IDS;
use crate::{
    config::Settings,
    profiles::{
        mcp,
        model::{self, Agent, Authentication, Project, Provider, Providers},
    },
    storage::{Storage, document::Document},
};
use std::collections::BTreeMap;

impl ProfileStore {
    pub(in crate::profiles) async fn load(
        settings: &Settings,
        storage: &Storage,
        authentication: Authentication,
    ) -> Result<ProfileStore, String> {
        let _lease = load_lease(&settings.state_dir).await?;
        let mcp = Document::<mcp::Servers>::load(storage.database.with_file_name("mcp.json"))?;
        mcp.value.validate()?;
        let mut documents = ProfileStore {
            mcp,
            providers: Document::<Providers>::load(settings.state_dir.join("connections.json"))?,
            project: Document::<Project>::load(storage.database.with_file_name("agents.json"))?,
            global: Document::<Project>::load(settings.state_dir.join("agents.json"))?,
        };
        validate(&documents)?;
        for document in [&mut documents.project, &mut documents.global] {
            let mut migrated = document.value.clone();
            if migrated.migrate()? {
                document.save(migrated)?;
            }
        }
        if starts_a_new_project(&documents, settings) {
            add_first_agent(&mut documents, settings, authentication)?;
        }
        Ok(documents)
    }
}

fn validate(documents: &ProfileStore) -> Result<(), String> {
    validate_providers(&documents.providers.value)?;
    validate_project(&documents.project.value)?;
    validate_project(&documents.global.value)
}
pub(super) fn validate_providers(providers: &Providers) -> Result<(), String> {
    if providers.schema != 1 {
        return Err("Unsupported profile file version".into());
    }
    if providers.profiles.len() > model::MAX_PROVIDERS {
        return Err("Too many provider or agent profiles".into());
    }
    for (id, provider) in &providers.profiles {
        provider.validate()?;
        if id != &provider.id {
            return Err("Invalid provider identity".into());
        }
    }
    Ok(())
}
pub(super) fn validate_project(project: &Project) -> Result<(), String> {
    if project.agents.len() > catalog::MAX_AGENTS {
        return Err("Too many provider or agent profiles".into());
    }
    for (id, agent) in &project.agents {
        agent.validate()?;
        if id != &agent.id {
            return Err("Invalid agent identity".into());
        }
    }
    Ok(())
}

/// A configured connection starts a new project with its own agent, unless a
/// global agent already lets it start.
fn starts_a_new_project(documents: &ProfileStore, settings: &Settings) -> bool {
    documents.project.revision().is_none()
        && documents.project.value.agents.is_empty()
        && documents.global.value.agents.is_empty()
        && if settings.provider.is_local() {
            !settings.model.is_empty()
        } else {
            !settings.base_url.is_empty()
        }
}

/// The launch options' connection, saved once per workspace with how it
/// authenticates, and an agent with every tool on it. A key the launch read
/// from the environment is saved as its variable's name, never as its value.
fn add_first_agent(
    documents: &mut ProfileStore,
    settings: &Settings,
    authentication: Authentication,
) -> Result<(), String> {
    let digest = crate::digest::sha256_hex(settings.workspace.as_os_str().as_encoded_bytes());
    let id = format!("imported-{}", &digest[..12]);
    let agent = Agent {
        global: false,
        id: "code".into(),
        label: "Code".into(),
        provider: id.clone(),
        model: settings.model.clone(),
        reasoning_effort: settings.reasoning_effort.clone(),
        vision: false,
        skills: Vec::new(),
        mcp: BTreeMap::new(),
        context_window: settings.context_window,
        max_output_tokens: settings.max_output_tokens,
        thinking_budget: settings.thinking_budget,
        llama_generation: settings.llama_generation.clone(),
        description: String::new(),
        delegate_when: String::new(),
        instructions: String::new(),
        tools: DEFAULT_TOOL_IDS.iter().map(|s| (*s).into()).collect(),
    };
    agent.validate()?;
    let mut project = documents.project.value.clone();
    project.selected = Some(agent.id.clone());
    project.agents.insert(agent.id.clone(), agent);
    if !documents.providers.value.profiles.contains_key(&id) {
        let provider = Provider {
            subscription: None,
            kind: settings.provider,
            id: id.clone(),
            label: "Imported connection".into(),
            base_url: settings.base_url.clone(),
            authentication,
            llama_binary: None,
            timeout_seconds: settings.provider_timeout_seconds,
        };
        provider.validate()?;
        provider.check_credential_transport()?;
        // One more than the store may hold would be refused at every later
        // launch, of every project.
        documents.providers.value.check_room()?;
        let mut updated = documents.providers.value.clone();
        updated.profiles.insert(id.clone(), provider);
        documents
            .providers
            .save_pair(updated, &mut documents.project, project)
    } else {
        documents.project.save(project)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "Invalid fixtures fail the test")]
    use super::*;
    use crate::profiles::model::PROJECT_SCHEMA;
    use clap::Parser;

    fn settings(workspace: &std::path::Path, state: &std::path::Path, base: &str) -> Settings {
        let cli = crate::config::Cli::try_parse_from([
            "roomkit-code",
            workspace.to_str().unwrap(),
            "--state-dir",
            state.to_str().unwrap(),
            "--base-url",
            base,
            "--model",
            "fixture-model",
        ])
        .unwrap();
        Settings::load(&cli).unwrap()
    }

    fn write_private(path: &std::path::Path, value: &serde_json::Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    #[tokio::test]
    async fn a_configured_connection_starts_a_new_project_with_its_own_agent() {
        let workspace = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let mut settings = settings(workspace.path(), state.path(), "http://127.0.0.1:9/v1");
        settings.max_output_tokens = Some(4096);
        settings.reasoning_effort = Some("low".into());
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let documents = ProfileStore::load(&settings, &storage, Authentication::None)
            .await
            .unwrap();
        let agent = &documents.project.value.agents["code"];
        assert_eq!(agent.model, "fixture-model");
        assert_eq!(agent.max_output_tokens, Some(4096));
        assert_eq!(agent.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(agent.tools.len(), DEFAULT_TOOL_IDS.len());
        assert_eq!(documents.project.value.selected.as_deref(), Some("code"));
        assert!(
            documents
                .providers
                .value
                .profiles
                .contains_key(&agent.provider)
        );
    }

    /// A launch that brings its connection to a store already full is
    /// refused: saved, the connection would make every later launch fail.
    #[tokio::test]
    async fn a_full_store_refuses_one_more_connection_from_a_launch() {
        let state = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let settings_of = |workspace: &std::path::Path| {
            settings(workspace, state.path(), "http://127.0.0.1:9/v1")
        };
        let settings = settings_of(first.path());
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let documents = ProfileStore::load(&settings, &storage, Authentication::None)
            .await
            .unwrap();
        let mut full = documents.providers.value.clone();
        let imported = full.profiles.values().next().unwrap().clone();
        for index in full.profiles.len()..model::MAX_PROVIDERS {
            let mut copy = imported.clone();
            copy.id = format!("copy-{index}");
            full.profiles.insert(copy.id.clone(), copy);
        }
        let mut providers = documents.providers;
        providers.save(full).unwrap();

        let second = tempfile::tempdir().unwrap();
        let settings = settings_of(second.path());
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let refused = ProfileStore::load(&settings, &storage, Authentication::None).await;
        assert!(refused.is_err_and(|error| error.to_string().contains("Maximum of 128")));
        // The store still opens for the project that has its agent.
        let settings = settings_of(first.path());
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let again = ProfileStore::load(&settings, &storage, Authentication::None).await;
        assert_eq!(
            again.unwrap().providers.value.profiles.len(),
            model::MAX_PROVIDERS
        );
    }

    /// A key read from the environment was copied into the profile: a
    /// rotated variable was then ignored, and the key lay on disk.
    #[tokio::test]
    async fn a_key_from_the_environment_is_saved_as_its_variable_s_name() {
        let workspace = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let settings = settings(workspace.path(), state.path(), "http://127.0.0.1:9/v1");
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let authentication = Authentication::Environment {
            variable: "ROOMKIT_API_KEY".into(),
        };
        ProfileStore::load(&settings, &storage, authentication)
            .await
            .unwrap();
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(settings.state_dir.join("connections.json")).unwrap(),
        )
        .unwrap();
        let connections = saved["profiles"].as_object().unwrap();
        let connection = connections.values().next().unwrap();
        assert_eq!(
            connection["authentication"],
            serde_json::json!({"kind": "environment", "variable": "ROOMKIT_API_KEY"})
        );
    }

    #[tokio::test]
    async fn a_global_agent_lets_a_new_project_start_without_its_own() {
        let workspace = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let settings = settings(workspace.path(), state.path(), "http://127.0.0.1:9/v1");
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let shared = serde_json::json!({
            "id": "shared", "label": "Shared", "provider": "p", "model": "m",
            "instructions": "", "tools": [],
        });
        write_private(
            &settings.state_dir.join("agents.json"),
            &serde_json::json!({"schema": PROJECT_SCHEMA, "agents": {"shared": shared}}),
        );
        let documents = ProfileStore::load(&settings, &storage, Authentication::None)
            .await
            .unwrap();
        assert!(documents.project.value.agents.is_empty());
        assert!(documents.providers.value.profiles.is_empty());
    }

    #[tokio::test]
    async fn an_agent_stored_under_another_id_is_refused() {
        let workspace = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let settings = settings(workspace.path(), state.path(), "http://127.0.0.1:9/v1");
        let storage = Storage::open(&settings.state_dir, &settings.workspace).unwrap();
        let agent = serde_json::json!({
            "id": "real", "label": "Real", "provider": "p", "model": "m",
            "instructions": "", "tools": [],
        });
        write_private(
            &settings.state_dir.join("agents.json"),
            &serde_json::json!({"schema": PROJECT_SCHEMA, "agents": {"alias": agent}}),
        );
        let error = ProfileStore::load(&settings, &storage, Authentication::None)
            .await
            .err();
        assert_eq!(error.as_deref(), Some("Invalid agent identity"));
    }
}
