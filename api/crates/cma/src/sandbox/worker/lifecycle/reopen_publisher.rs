use std::cell::Cell;
use std::collections::BTreeMap;
use std::future::Future;

use layer2_core::sandbox::store::{SandboxStoreError, WorktreeStore};
use layer2_core::sandbox::{Agent, Worktree, WorktreeStatus};
use layer3_adapter::reopen_diagnostics::{self, Trace};

use super::SandboxWorker;

tokio::task_local! {
    static FAILURE_PUBLICATION: Cell<Option<&'static str>>;
}

pub(super) async fn trace_reopen(
    operation: impl Future<Output = Result<(), SandboxStoreError>>,
) -> Result<(), SandboxStoreError> {
    let trace = Trace::new(uuid::Uuid::new_v4(), "publisher_preparation");
    let phase = trace.phase("publisher_reopen");
    trace
        .run(FAILURE_PUBLICATION.scope(Cell::new(None), async {
            let result = operation.await;
            let outcome = match &result {
                Ok(()) => FAILURE_PUBLICATION.with(Cell::get).unwrap_or("ok"),
                Err(SandboxStoreError::Conflict) => "conflict",
                Err(_) => "error",
            };
            phase.finish(outcome);
            result
        }))
        .await
}

// Publishing a lifecycle retry or refusal also returns Ok to the scheduler.
pub(super) fn record_failure_publication(outcome: &'static str) {
    let _ = FAILURE_PUBLICATION.try_with(|publication| publication.set(Some(outcome)));
}

pub(super) async fn measure<T, E>(
    name: &'static str,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let phase = reopen_diagnostics::phase(name);
    let result = operation.await;
    phase.finish(if result.is_ok() { "ok" } else { "error" });
    result
}

pub(super) fn relay_trace(agent: &Agent) -> Trace {
    let trace = Trace::new(uuid::Uuid::new_v4(), "publisher");
    if let Some(preparation) = reopen_diagnostics::current() {
        preparation.phase("relay_dispatch").finish("ok");
        tracing::info!(preparation_attempt_id = %preparation.attempt(),
            attempt_id = %trace.attempt(), agent_id = %agent.id,
            "Retained runtime reopen publisher linked to relay");
    }
    trace
}

impl SandboxWorker {
    pub(super) async fn lifecycle_worktrees(
        &self,
        agents: &[&Agent],
    ) -> Result<BTreeMap<layer2_core::AgentId, Worktree>, SandboxStoreError> {
        let mut worktrees = BTreeMap::new();
        for agent in agents {
            let worktree =
                WorktreeStore::get_worktree(self.dependencies.store.as_ref(), &agent.worktree_id)
                    .await?
                    .ok_or(SandboxStoreError::NotFound)?;
            if worktree.status != WorktreeStatus::Ready
                || agent.validate_prerequisites(&worktree).is_err()
            {
                return Err(SandboxStoreError::Corrupt(
                    "restored agent worktree lineage is invalid".into(),
                ));
            }
            worktrees.insert(agent.id.clone(), worktree);
        }
        Ok(worktrees)
    }
}

#[cfg(test)]
#[path = "reopen_publisher_tests.rs"]
mod tests;
