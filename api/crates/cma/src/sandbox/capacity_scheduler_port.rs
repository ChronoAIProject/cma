//! Wire accepted capacity recovery to the existing Mongo discovery and Agent worker.

use std::sync::Arc;

use cma_sandbox_ops::{
    capacity_scheduler::{AcceptedRecovery, CapacityRecoverySweep, RecoveryPage},
    capacity_scheduler_commit::counts_recorded_completion,
    capacity_scheduler_rules::RecoveryLane,
};
use layer2_core::sandbox::agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest};

use super::agent_worker::AgentWorker;
use crate::store::{
    agent_capacity_recovery::{RecoveryCursor, RecoveryService, RecoveryStream},
    MongoSandboxStore,
};

struct Production {
    store: Arc<MongoSandboxStore>,
    service: Arc<RecoveryService>,
    worker: Arc<AgentWorker>,
}

#[async_trait::async_trait]
impl AcceptedRecovery<RecoveryCursor> for Production {
    async fn installed(&self) -> Result<bool, RecoveryError> {
        self.store.capacity_recovery_work_exists().await
    }

    async fn discover(
        &self,
        lane: RecoveryLane,
        after: Option<&RecoveryCursor>,
        now: &str,
    ) -> Result<RecoveryPage<RecoveryCursor>, RecoveryError> {
        let stream = match lane {
            RecoveryLane::Admitted => RecoveryStream::Admitted,
            RecoveryLane::ExpiredLease => RecoveryStream::ExpiredLease,
        };
        let page = self.service.discover(stream, after, now).await?;
        Ok(RecoveryPage {
            requests: page.requests,
            next: page.next,
        })
    }

    async fn run(&self, request: &RecoveryRequest) -> Result<bool, RecoveryError> {
        let outcome = self
            .worker
            .run_accepted_capacity_recovery(&self.service, request)
            .await?;
        Ok(counts_recorded_completion(outcome))
    }
}

pub(super) fn capacity_recovery_sweep(
    store: Arc<MongoSandboxStore>,
    service: Arc<RecoveryService>,
    worker: Arc<AgentWorker>,
) -> Arc<CapacityRecoverySweep<RecoveryCursor>> {
    Arc::new(CapacityRecoverySweep::new(Arc::new(Production {
        store,
        service,
        worker,
    })))
}
