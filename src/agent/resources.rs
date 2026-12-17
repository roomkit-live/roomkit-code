//! What every agent of a launch shares: the workspace's tools, processes,
//! plans and the services their turns report to.
use super::*;

/// Application-scoped resources survive turn, agent and connection changes.
/// Tool adapters derive archive/process ownership from the room and agent IDs.
pub(crate) struct Resources {
    followers: tokio_util::task::TaskTracker,
    stop_followers: tokio_util::sync::CancellationToken,
    pub messages: Arc<crate::messages::Messages>,
    pub instructions: Arc<crate::instructions::Instructions>,
    /// Each conversation's compactions, for the agents whose memory compacts.
    pub compactions: Arc<crate::compaction::Compactions>,
    pub plans: Arc<crate::plans::Plans>,
    /// Files each conversation's agents changed or read.
    pub files: Arc<crate::files::Files>,
    pub performance: Arc<crate::diagnostics::Performance>,
    /// The application's own guide, shared by every agent.
    pub docs: Arc<dyn DocsBackend>,
    pub file_access: Arc<crate::file_access::FileAccess>,
    pub mutations: Workspace,
    pub processes: ProcessSession,
    /// Every agent's shell: one, which follows the background jobs its
    /// commands leave until they end, and stops them when the application
    /// closes.
    pub shell: ShellTool,
    pub(super) command_env: roomkit_tools_process::CommandEnv,
    pub outputs: OutputStore,
    pub search: WebSearchTool,
    pub fetch: WebFetchTool,
    pub(crate) computer: Arc<crate::machines::Machines>,
    /// The agents a task can be handed to, which the profiles keep current.
    pub roster: Arc<crate::delegation::Roster>,
    /// What the status line says of each conversation's latest task.
    pub tasks: Arc<crate::delegation::Tasks>,
    /// What each turn is told of how its agent's previous turn ended, and
    /// of a restart since.
    pub turn_ends: Arc<crate::turn_ends::TurnEnds>,
}

impl Resources {
    pub async fn new(settings: &crate::config::Settings, state: &Path) -> Result<Self> {
        let root = &settings.workspace;
        let global = &settings.state_dir;
        let command_env = crate::command_env::command_env(&settings.inherit_env);
        let mutations = Workspace::new(root).await?;
        // Small immediate pages leave room for the JSON envelope in the bounded
        // terminal projection. Large captures remain in separately paged archives.
        let output_limits = OutputLimits {
            max_read_bytes: 4096,
            ..OutputLimits::default()
        };
        let outputs = OutputStore::new(Some(state), output_limits).await?;
        let processes = ProcessSession::new(root)
            .await?
            .with_limits(process_limits(settings.unattended))?
            .with_env(command_env.clone())?
            .with_output_store(outputs.clone())?;
        // Its background commands are processes: listed, read and told.
        let shell = ShellTool::new(root)
            .await?
            .with_processes(processes.clone())
            .with_limits(shell_limits(settings.unattended))?
            .with_env(command_env.clone())?
            .with_output_store(outputs.clone());
        let search_limits = SearchLimits {
            max_output_bytes: 48 * 1024,
            ..SearchLimits::default()
        };
        let fetch_limits = WebFetchLimits {
            max_output_bytes: 8192,
            ..WebFetchLimits::default()
        };
        let plans = Arc::new(crate::plans::Plans::new(state.join("plans")));
        let files = crate::files::Files::new(root);
        let compactions = Arc::new(crate::compaction::Compactions::new(
            &state.join("compactions"),
        ));
        // A summary carries the plans and the files changed, as recorded.
        compactions.carry(crate::compaction::Recorded::new(
            plans.clone(),
            files.clone(),
        ));
        Ok(Self {
            instructions: crate::instructions::Instructions::new(root, global),
            compactions,
            performance: Arc::default(),
            plans,
            files,
            docs: crate::docs::guide(global)?,
            file_access: Arc::new(crate::file_access::FileAccess::new(root, state, global)?),
            mutations,
            processes,
            shell,
            command_env,
            outputs,
            search: WebSearchTool::new(Arc::new(ExaSearch::new(SearchHttpConfig::default())?))
                .with_limits(search_limits)?,
            computer: Arc::new(crate::machines::Machines::new(settings)),
            fetch: WebFetchTool::new().with_limits(fetch_limits)?,
            roster: Arc::default(),
            tasks: Arc::default(),
            turn_ends: Arc::default(),
            messages: Arc::default(),
            followers: Default::default(),
            stop_followers: Default::default(),
        })
    }

    /// Release every resource. `leave_processes` lets the running processes
    /// go instead of stopping them: an unattended launch exits while a server
    /// it started must still answer the check that follows.
    pub async fn close(&self, leave_processes: bool) -> bool {
        let plans = self.plans.close().await;
        let (processes, shell) = if leave_processes {
            (self.processes.detach().await, self.shell.detach().await)
        } else {
            (self.processes.close().await, self.shell.close().await)
        };
        let outputs = self.outputs.close().await;
        plans && processes && shell && outputs
    }

    pub(crate) fn follow(&self, work: impl std::future::Future<Output = ()> + Send + 'static) {
        let stop = self.stop_followers.clone();
        self.followers.spawn(async move {
            tokio::select! { biased; () = stop.cancelled() => {}, () = work => {} }
        });
    }
    pub(crate) async fn stop_following(&self) {
        self.stop_followers.cancel();
        self.followers.close();
        self.followers.wait().await;
    }

    /// Tell each agent when a background job it started ends, a process or
    /// what a shell command left running, from now until the resources
    /// close: the agent reads it in a turn of its own, or in the turn it is
    /// running.
    pub fn follow_job_ends(&self, kit: &roomkit::RoomKit<roomkit_providers_sqlite::SqliteStore>) {
        for ends in [self.processes.ends(), self.shell.ends()] {
            let kit = kit.clone();
            self.follow(async move { roomkit_tools_roomkit::notify_job_ends(&kit, ends).await });
        }
    }
}

/// Interactive agents receive completion messages. Keep a long read from
/// blocking all the other work a model could request in its next round.
pub(crate) const INTERACTIVE_WAIT_MS: u64 = 5_000;

/// A deliberate wait for exit wakes on a message, cancellation or completion.
/// Leave the same margin as for a foreground command before tool timeout.
pub(crate) const PROCESS_EXIT_WAIT: std::time::Duration =
    std::time::Duration::from_secs(crate::timeouts::shell_max_seconds(false));

pub(crate) fn process_wait(name: &str, args: &roomkit::model::Metadata) -> bool {
    match name {
        "process_read" => args
            .get("wait_ms")
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|n| n > 0),
        "process_status" => args.get("wait_for_exit").is_some_and(|v| v == true),
        _ => false,
    }
}

pub(crate) fn process_limits(unattended: bool) -> ProcessLimits {
    ProcessLimits {
        max_read_bytes: 4096,
        max_wait_ms: if unattended {
            crate::timeouts::shell_max_seconds(false) * 1000
        } else {
            INTERACTIVE_WAIT_MS
        },
        ..ProcessLimits::default()
    }
}
