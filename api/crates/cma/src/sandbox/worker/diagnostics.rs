//! Routed fixture entry points and their test diagnostics.

use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin, Phase};
use std::cell::Cell;

tokio::task_local! { static ORIGIN: Cell<Origin>; }

pub(super) fn executing() {
    // Execution includes protected authority renewal; do not infer a finer cause.
    let _ = ORIGIN.try_with(|origin| origin.set(Origin::Execute));
}

impl SandboxWorker {
    pub(in crate::sandbox) fn run_one_diagnostic(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, LifecycleTaskFailure>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move {
            let attempt = LifecycleAttempt::new(Phase::Execution, None);
            ORIGIN
                .scope(Cell::new(Origin::Claim), async {
                    self.run_one_inner(&id, now)
                        .await
                        .map_err(|error| attempt.store(ORIGIN.with(Cell::get), error))
                })
                .await
        })
    }
}

impl SandboxWorker {
    fn fixture_dispatch_routing(&self) -> DispatchRouting {
        if self
            .scoped_operations
            .get()
            .is_some_and(|work| work.use_fixture_worker_member())
        {
            DispatchRouting::fixture_for(&self.config.holder)
        } else {
            DispatchRouting::fixture()
        }
    }

    pub(crate) async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        self.run_due_in(now, &self.fixture_dispatch_routing()).await
    }

    /// Run one claimed item behind a boxed boundary so callers do not inherit
    /// the full execution and renewal state-machine stack frame.
    pub(crate) fn run_one(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move { self.run_one_inner(&id, now).await })
    }

    async fn run_one_inner(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        self.run_fixture_operation(id, &self.fixture_dispatch_routing(), now)
            .await
    }
}
