//! Shared restart/loss routing binds ordinary reconnect to a snapshot-checked
//! revision with no capacity-recovery carrier or surviving publication.
use super::{recovery::RestrictedRecoveryRuntime, AgentWorker};
use crate::store::agent_capacity_recovery::{RecoveryService, RestartDecision};
use cma_sandbox_ops::agent_worker::capacity_reconnect::reconnect_retained_capacity;
use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::CapacityReconnectEvidence;
pub(crate) use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::ReconnectAction;
use layer2_core::{
    sandbox::agent_capacity_recovery::ports::{CapacityRecoveryRuntime, RecoveryError},
    AgentId,
};
use std::sync::Arc;

#[async_trait::async_trait]
pub(crate) trait CapacityRecoveryReconnect: Send + Sync {
    async fn route(&self, id: &AgentId) -> Result<ReconnectAction, RecoveryError>;
}

pub(crate) struct RecoveryReconnect<R> {
    service: Arc<RecoveryService>,
    runtime: R,
    holder: String,
}

impl<R: CapacityRecoveryRuntime> RecoveryReconnect<R> {
    pub(crate) fn new(service: Arc<RecoveryService>, runtime: R, holder: String) -> Self {
        Self {
            service,
            runtime,
            holder,
        }
    }
}

#[async_trait::async_trait]
impl<R: CapacityRecoveryRuntime> CapacityRecoveryReconnect for RecoveryReconnect<R> {
    async fn route(&self, id: &AgentId) -> Result<ReconnectAction, RecoveryError> {
        let evidence = match self.service.restart_decision(id).await? {
            RestartDecision::Ordinary { expected_revision } => {
                CapacityReconnectEvidence::Ordinary { expected_revision }
            }
            RestartDecision::Deferred => CapacityReconnectEvidence::Deferred,
            RestartDecision::Completed(request) => CapacityReconnectEvidence::Completed(request),
        };
        // The accepted path rechecks current work authority around native IO.
        reconnect_retained_capacity(evidence, |request| async move {
            self.service
                .run_accepted(&self.runtime, &request, &self.holder)
                .await
        })
        .await
    }
}

impl AgentWorker {
    #[cfg(test)]
    pub(crate) fn install_capacity_restart_for_test(
        &self,
        router: Arc<dyn CapacityRecoveryReconnect>,
    ) {
        self.capacity_restart
            .set(router)
            .unwrap_or_else(|_| panic!("capacity recovery restart is assembled once"));
    }

    pub(super) fn install_capacity_restart(&self, service: Arc<RecoveryService>) {
        let runtime = RestrictedRecoveryRuntime::new(
            self.dependencies.adapter.clone(),
            self.dependencies.registry.clone(),
            self.dependencies.updates.clone(),
        );
        self.capacity_restart
            .set(Arc::new(RecoveryReconnect::new(
                service,
                runtime,
                self.config.holder.clone(),
            )))
            .unwrap_or_else(|_| panic!("capacity recovery restart is assembled once"));
    }
}
