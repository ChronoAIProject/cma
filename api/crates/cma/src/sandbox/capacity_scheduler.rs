//! Wire accepted capacity recovery to the existing Mongo discovery and Agent worker.

use std::{sync::Arc, time::SystemTime};

use cma_sandbox_ops::{
    capacity_scheduler::{AcceptedRecovery, CapacityRecoverySweep as OpsSweep, RecoveryPage},
    capacity_scheduler_rules::{recorded_capacity_completion, RecoveryLane},
};
use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    state::{RecoveryPhase, RecoveryRequest},
};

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
        let recorded = match outcome {
            CommitOutcome::Recorded(work) => Some(work.phase == RecoveryPhase::Completed),
            CommitOutcome::KnownAbort | CommitOutcome::Unknown => None,
        };
        Ok(recorded_capacity_completion(recorded))
    }
}

pub(super) struct CapacityRecoverySweep(OpsSweep<RecoveryCursor>);

impl CapacityRecoverySweep {
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        service: Arc<RecoveryService>,
        worker: Arc<AgentWorker>,
    ) -> Arc<Self> {
        Arc::new(Self(OpsSweep::new(Arc::new(Production {
            store,
            service,
            worker,
        }))))
    }

    pub(super) async fn run_due(&self, now: SystemTime) -> Result<usize, RecoveryError> {
        self.0.run_due(now).await
    }
}
