//! Advertise the execution environment while this worker serves turns.
use super::{
    WorkerArgs,
    metrics::Sampler,
    registry::{Registry, Worker},
};
use crate::Result;
use std::time::Duration;
use tokio::{sync::watch, task::JoinHandle, time::sleep};

/// How long a worker's heartbeats may fail before it stops.
const UNREACHABLE_FOR: Duration = Duration::from_secs(5 * 60);

pub(crate) struct Presence {
    heartbeat: JoinHandle<String>,
    registry: Registry,
    name: String,
    instance: String,
}
impl Presence {
    pub(crate) async fn retire(self) {
        self.heartbeat.abort();
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.registry.retire(&self.name, &self.instance),
        )
        .await;
    }
}
impl Drop for Presence {
    fn drop(&mut self) {
        self.heartbeat.abort();
    }
}
pub(crate) async fn worker_failure(presence: &mut Option<Presence>) -> String {
    match presence {
        Some(p) => (&mut p.heartbeat).await.unwrap_or_else(|e| e.to_string()),
        None => std::future::pending().await,
    }
}
pub(crate) async fn advertise(
    inventory: &super::Inventory,
    args: &WorkerArgs,
    profiles: Vec<super::WorkerProfile>,
    executor: &roomkit::TurnExecutor,
    workspace: &std::path::Path,
) -> Result<Presence> {
    let registry = inventory.registry.clone();
    let mut sampler = Sampler::default();
    let workspace = workspace.to_owned();
    let ((git_repository, checkout), metrics) = tokio::join!(
        super::revision::Checkout::sample(&workspace),
        sampler.read()
    );
    let worker = Worker {
        commit_tests: git_repository.is_some(),
        git_repository,
        checkout,
        name: args.name()?,
        workspace: Some(workspace.display().to_string()),
        version: Some(crate::updates::CURRENT.into()),
        instance: executor.executor_id().into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        model: profiles.first().map(|p| p.model.clone()),
        profiles,
        host_os: args.host_os().map(str::to_owned),
        labels: args.labels(),
        slots: args.slots(),
        metrics,
    };
    if !registry.publish(&worker).await? {
        return Err(format!("Worker name {} is already online", worker.name).into());
    }
    let name = worker.name.clone();
    let instance = worker.instance.clone();
    let registry_copy = registry.clone();
    let heartbeat = tokio::spawn(async move {
        let (updates, latest) = watch::channel(worker);
        tokio::select! {
            reason = publish_heartbeats(&registry, latest) => reason,
            never = sample(&workspace, sampler, updates) => never,
        }
    });
    Ok(Presence {
        heartbeat,
        registry: registry_copy,
        name,
        instance,
    })
}

/// Sampling a slow checkout or an unavailable system tool does not delay
/// renewal. The heartbeat continues to publish the last completed sample.
async fn sample(
    workspace: &std::path::Path,
    mut sampler: Sampler,
    updates: watch::Sender<Worker>,
) -> ! {
    let mut sampled = tokio::time::Instant::now();
    loop {
        sleep(Duration::from_secs(2)).await;
        let (git, metrics) = if sampled.elapsed() >= Duration::from_secs(30) {
            let (git, metrics) =
                tokio::join!(super::revision::Checkout::sample(workspace), sampler.read());
            sampled = tokio::time::Instant::now();
            (Some(git), metrics)
        } else {
            (None, sampler.read().await)
        };
        updates.send_modify(|worker| {
            worker.metrics = metrics;
            if let Some(git) = git {
                (worker.git_repository, worker.checkout) = git;
                worker.commit_tests = worker.git_repository.is_some();
            }
        });
    }
}

async fn publish_heartbeats(registry: &Registry, latest: watch::Receiver<Worker>) -> String {
    let mut unreachable: Option<tokio::time::Instant> = None;
    loop {
        sleep(Duration::from_secs(2)).await;
        let worker = latest.borrow().clone();
        match registry.publish(&worker).await {
            Ok(true) => {
                if unreachable.take().is_some() {
                    crate::stderr::say("Executor pool reached again: this worker is listed.");
                }
            }
            Ok(false) => {
                return format!("Worker name {} was taken by another instance", worker.name);
            }
            // The pool lists a worker as offline ten seconds after its
            // last heartbeat: one that cannot publish says so, then
            // stops rather than serve nobody without end.
            Err(error) => match unreachable {
                None => {
                    crate::stderr::say(&format!(
                        "{error}: this worker is not listed until it is reached again."
                    ));
                    unreachable = Some(tokio::time::Instant::now());
                }
                Some(since) if since.elapsed() >= UNREACHABLE_FOR => {
                    return format!("{error} for {} minutes", UNREACHABLE_FOR.as_secs() / 60);
                }
                Some(_) => {}
            },
        }
    }
}
