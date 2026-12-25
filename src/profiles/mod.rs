//! User connections and project agent composition, independent of terminal widgets.
mod assembly;
mod conversation;
mod deletion;
mod discovery;
mod executors;
pub(crate) mod mcp;
pub(crate) mod model;
mod model_choice;
mod pending;
mod provider;
mod readiness;
mod reasoning;
mod runtime;
pub(crate) mod sidebar;
mod skills;
mod slot;
mod state;
mod store;
mod subscription_form;
mod subscriptions;
mod targets;
mod ui;
mod views;
pub(crate) mod voice;
mod worker;

use roomkit::model::{Access, ChannelId};
use roomkit::{ListBindingsOptions, RoomKit};
use roomkit_ai::AiTool;
use roomkit_providers_sqlite::SqliteStore;
use roomkit_tui::protocol::ModelInfo;
use roomkit_tui_engine::SessionConfig;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

use crate::tool_catalog::DEFAULT_TOOL_IDS;
use crate::{
    agent::{CodeAgent, Inventory, PreparedAgent},
    config::Settings,
    storage::Storage,
};
#[cfg(test)]
pub(crate) use discovery::FIXED_ENDPOINT_SERVER;
pub(crate) use mcp::McpTools;
use model::{Agent, Authentication, Provider};
use pending::PendingUi;
#[cfg(test)]
pub(crate) use provider::GEMINI_SERVER;
use runtime::AgentRuntime;
use slot::AgentSlot;
use store::{ProfileStore, Scope};
pub(crate) use store::{profile_edit_lease, voice_connections};
pub(crate) use worker::profile_id;

pub(crate) struct Profiles {
    pub(crate) gui: bool,
    pub(crate) executors: executors::Service,
    pub(crate) policy: crate::permissions::Policy,
    pub(crate) plans: Arc<crate::plans::PlanView>,
    compact_tools: bool,
    require_tool_intent: bool,
    /// Rounds of tool calls one turn of an agent may run.
    max_tool_rounds: u32,
    /// No person answers approvals in this launch.
    unattended: bool,
    /// An unattended launch in Plan mode, which keeps the plan tools.
    planning: bool,
    /// What serves every agent's `ask_user`, in an attended launch.
    pub(crate) asking: Option<roomkit_ai::HumanInputToolHandler>,
    workspace: PathBuf,
    state_dir: PathBuf,
    pub(crate) diagnostics: Arc<crate::diagnostics::Diagnostics>,
    pub(crate) accounts: Arc<crate::accounts::Accounts>,
    pub(crate) resources: crate::agent::Resources,
    pub(crate) processes: Arc<crate::processes::Processes>,
    pub(crate) images: Arc<crate::images::Images>,
    skills: skills::Service,
    pub(crate) mcp_service: Arc<mcp::Service>,
    project_memory: roomkit_tools_memory::MemoryTool,
    conversation_store: Option<SqliteStore>,
    /// The context capacity each connection's server reported for its
    /// models in its latest listing, by connection and model.
    reported: std::sync::Mutex<std::collections::HashMap<(String, String), u64>>,
    pub(crate) local_models: crate::local_models::LocalModels,
    pub(crate) uzu: crate::providers::uzu::Models,
    state: Mutex<State>,
}

struct State {
    runtime: AgentRuntime,
    store: ProfileStore,
    pending: Option<PendingUi>,
    /// The price the configuration states for one server and model.
    configured_price: Option<ConfiguredPrice>,
}

/// The tokens `profile`'s history compacts under: its context capacity, else
/// the kit's catalogue's window for its model, or the input past which the
/// catalogue's price for it rises when that is smaller.
/// None without a window: the agent keeps its window of messages.
fn ceiling(
    profile: &Agent,
    kind: crate::providers::ProviderKind,
    reported: Option<u64>,
) -> Option<u64> {
    let listed = kind
        .models()
        .into_iter()
        .find(|entry| entry.id == profile.model);
    let window = profile
        .context_window
        .or(reported)
        .or_else(|| listed.as_ref().and_then(|entry| entry.context_window))
        .or_else(|| {
            (kind == crate::providers::ProviderKind::LlamaCpp)
                .then_some(crate::local_models::DEFAULT_CONTEXT.into())
        });
    let price = listed
        .and_then(|entry| entry.pricing)
        .and_then(|pricing| pricing.long_context_threshold_tokens);
    crate::compaction::ceiling(window, price)
}

/// `[provider.pricing]`: the list price of `model` on `base_url`.
struct ConfiguredPrice {
    kind: crate::providers::ProviderKind,
    base_url: String,
    model: String,
    pricing: roomkit_ai::ModelPricing,
}

/// The list price of `model` on `connection`: the kit's catalogue, else the
/// one the configuration states for that server and model. A ChatGPT
/// account, which a plan bills, reads its model's API list price too: what
/// the conversation would cost per token.
fn list_price(
    connection: &Provider,
    model: &str,
    configured: Option<&ConfiguredPrice>,
) -> Option<roomkit_ai::ModelPricing> {
    connection
        .kind
        .models()
        .into_iter()
        .find(|entry| entry.id == model)
        .and_then(|entry| entry.pricing)
        .or_else(|| {
            configured
                .filter(|price| {
                    price.kind == connection.kind
                        && price.base_url == connection.base_url
                        && price.model == model
                })
                .map(|price| price.pricing.clone())
        })
}

impl Profiles {
    pub(crate) async fn close_models(&self) {
        self.local_models.close().await;
        self.uzu.close().await;
    }

    /// No person answers approvals in this launch.
    pub(crate) fn unattended(&self) -> bool {
        self.unattended
    }

    pub async fn load(
        settings: &Settings,
        storage: &Storage,
        authentication: Authentication,
        resources: Option<crate::agent::Resources>,
        conversation_store: Option<SqliteStore>,
    ) -> Result<Arc<Self>, String> {
        let diagnostics = crate::diagnostics::Diagnostics::open(
            storage.database.with_file_name("diagnostics.jsonl"),
            settings.debug,
        )
        .map_err(|_| "Cannot open the private diagnostic log")?;
        let store = ProfileStore::load(settings, storage, authentication).await?;
        let resources = match resources {
            Some(resources) => resources,
            None => crate::agent::Resources::new(
                settings,
                storage.database.parent().ok_or("Missing state directory")?,
            )
            .await
            .map_err(|_| "Could not initialize workspace tools")?,
        };
        let skills =
            skills::Service::open(settings.workspace.clone(), settings.state_dir.clone()).await?;
        let mut policy = crate::permissions::Policy::of_launch(settings.mode, settings.unattended);
        policy.identify_calls = settings.acp;
        policy.terminal = !settings.gui && !settings.acp;
        resources
            .roster
            .enable_pool(settings.executor_pool.is_some());
        // Nobody can answer a question in a launch nobody watches.
        let asking = (!settings.unattended && !settings.acp)
            .then(crate::ask_user::handler)
            .transpose()
            .map_err(|error| error.to_string())?;
        let requests = asking.as_ref().map(|asking| asking.handler().clone());
        let runtime = AgentRuntime::new(
            &resources,
            policy.clone(),
            requests,
            settings.remote_worker.is_some() || settings.executor_pool.is_some(),
        );
        let executors = executors::Service::open(settings, &resources.tasks)?;
        let mcp_service = Arc::new(mcp::Service::with_memory(settings.memory.server()));
        let project_memory = crate::project_memory::bind(settings, &mcp_service).await?;
        Ok(Arc::new(Self {
            gui: settings.gui,
            project_memory,
            conversation_store,
            executors,
            local_models: Default::default(),
            uzu: crate::providers::uzu::Models::new(
                settings.gui,
                storage.database.with_file_name("uzu-checkpoints"),
                settings.persist_uzu_kv_cache,
            ),
            policy: policy.clone(),
            plans: crate::plans::PlanView::new((*resources.plans).clone()),
            compact_tools: settings.compact_tools,
            require_tool_intent: settings.require_tool_intent,
            max_tool_rounds: settings.max_tool_rounds,
            unattended: settings.unattended,
            planning: settings.unattended && settings.mode == crate::permissions::Mode::Plan,
            asking,
            skills,
            images: crate::images::Images::new(storage.database.with_file_name("attachments")),
            diagnostics,
            workspace: settings.workspace.clone(),
            state_dir: settings.state_dir.clone(),
            accounts: crate::accounts::Accounts::new(&settings.state_dir.join("auth"))?,
            processes: crate::processes::Processes::new(
                settings.gui,
                resources.processes.clone(),
                resources.shell.clone(),
            ),
            resources,
            mcp_service,
            reported: std::sync::Mutex::default(),
            state: Mutex::new(State {
                runtime,
                store,
                pending: None,
                configured_price: settings.pricing.clone().map(|pricing| ConfiguredPrice {
                    kind: settings.provider,
                    base_url: settings.base_url.clone(),
                    model: settings.model.clone(),
                    pricing,
                }),
            }),
        }))
    }

    /// Registers the agent the application opens with: the one `conversation`
    /// names, which the conversation it resumes designates, else the
    /// project's selection. A conversation's agent that no longer exists is
    /// not replaced: the view says why nothing can be sent.
    pub async fn initialize(
        &self,
        kit: &RoomKit<SqliteStore>,
        conversation: Option<ChannelId>,
    ) -> Result<ChannelId, String> {
        let mut state = self.state.lock().await;
        // A launch nobody watches ends with its turn, before a task it handed
        // over could end: no agent is served the delegation tools then.
        if !self.unattended {
            state.register_remote(kit)?;
            state.runtime.delegation = Some(crate::delegation::handler(kit));
            state.refresh_roster();
        }
        let id = match &conversation {
            Some(agent) => agent.to_string(),
            None => state.store.selected().unwrap_or_else(|| "code".into()),
        };
        if conversation.is_some() && state.store.agent(&id).is_none() {
            state.runtime.setup_error = Some(gone(&id));
        }
        let channel = ChannelId::new(&id).map_err(|_| "Invalid agent ID")?;
        let assembled = if let Some(profile) = state.store.agent(&id) {
            let provider = state
                .store
                .provider(&profile.provider)
                .ok_or("Agent references an unknown provider")?;
            // A missing environment credential should not prevent opening its
            // settings. The view disables messages until configuration succeeds.
            match self.assemble(&profile, provider).await {
                Ok(assembled) => Some(assembled),
                Err(error) => {
                    state.runtime.setup_error = Some(error);
                    None
                }
            }
        } else {
            None
        };
        if let Some((agent, inventory)) = assembled {
            state.runtime.put(kit, &id, agent, inventory)?;
        } else {
            state.runtime.ensure_slot(kit, &id)?;
        }
        Ok(channel)
    }

    pub async fn configure_view(&self, view: &mut SessionConfig) {
        self.state.lock().await.view(view, &self.uzu);
    }

    /// The name of the connection agent `id` runs on.
    pub async fn provider_label(&self, id: &str) -> Option<String> {
        let state = self.state.lock().await;
        let agent = state.store.agent(id)?;
        Some(state.store.provider_label(&agent).to_owned())
    }

    pub(crate) async fn plan_agents(&self) -> Vec<String> {
        self.state
            .lock()
            .await
            .store
            .agents()
            .into_iter()
            .map(|(agent, _)| agent.id)
            .collect()
    }

    pub async fn tools(&self, id: &str) -> Vec<AiTool> {
        self.state
            .lock()
            .await
            .runtime
            .inventory
            .get(id)
            .map(|inventory| inventory.tools.clone())
            .unwrap_or_default()
    }
}

/// What a view says of a conversation whose agent `id` was deleted.
fn gone(id: &str) -> String {
    format!("This conversation's agent, {id}, no longer exists: select an agent with /agents")
}

#[cfg(test)]
mod tests;
