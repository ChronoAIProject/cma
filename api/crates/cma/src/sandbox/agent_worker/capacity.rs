//! Route capacity recovery through receipt-bound authority.
use std::sync::Arc;

use layer2_core::{
    sandbox::agent_capacity_recovery::{
        commands::{CapacityRecoveryCommands, RecoveryStatus},
        ports::{CommitOutcome, RecoveryError},
        state::{RecoveryRequest, RecoveryWork},
    },
    AgentId, Caller,
};

use super::AgentWorker;
use crate::store::agent_capacity_recovery::RecoveryService;

#[path = "capacity_recovery_ports.rs"]
mod recovery;

struct AuthorizedRecoveryCommands {
    service: Arc<RecoveryService>,
    worker: Arc<AgentWorker>,
}

#[async_trait::async_trait]
impl CapacityRecoveryCommands for AuthorizedRecoveryCommands {
    // formal: no decision — Forward this Caller, Agent and optional request to the original authorized status service.
    async fn status(
        &self,
        caller: &Caller,
        agent_id: &AgentId,
        request: Option<&RecoveryRequest>,
    ) -> Result<RecoveryStatus, RecoveryError> {
        self.service.status(caller, agent_id, request).await
    }

    // formal: no decision — Forward this Caller and request to the original transactional admission service.
    async fn admit(
        &self,
        caller: &Caller,
        request: &RecoveryRequest,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.service.admit(caller, request).await
    }

    // formal: no decision — Forward this Caller and request to the original receipt-bound foreground worker.
    async fn resume(
        &self,
        caller: &Caller,
        request: &RecoveryRequest,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.worker
            .run_capacity_recovery(&self.service, caller, request)
            .await
    }
}

pub(crate) mod reconnect {
    use crate::store::agent_capacity_recovery::RecoveryService;
    pub(crate) use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::ReconnectAction;
    use cma_sandbox_ops::agent_worker::capacity_restart::route_retained_capacity;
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
        // formal: no decision — Store the composed recovery service, runtime and holder.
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
        // formal: blocked — Bind discovery and the original accepted Store recheck. | RecoveryService futures | capacity_reconnect_plan, capacity_reconnect_completion | capacity_reconnect::raw_capacity_discovery_is_read_once_before_accepted_work
        async fn route(&self, id: &AgentId) -> Result<ReconnectAction, RecoveryError> {
            route_retained_capacity(self.service.restart_decision(id), |request| async move {
                self.service
                    .run_accepted(&self.runtime, &request, &self.holder)
                    .await
            })
            .await
        }
    }
}

impl AgentWorker {
    #[cfg(test)]
    pub(crate) fn install_capacity_restart_for_test(
        &self,
        router: std::sync::Arc<dyn reconnect::CapacityRecoveryReconnect>,
    ) {
        self.capacity_restart
            .set(router)
            .unwrap_or_else(|_| panic!("capacity recovery restart is assembled once"));
    }

    // formal: blocked — Install the composed recovery service in the shared one-time router. | OnceLock and native runtime composition | route_retained_capacity | capacity_reconnect::raw_capacity_discovery_is_read_once_before_accepted_work
    fn install_capacity_restart(
        &self,
        service: std::sync::Arc<crate::store::agent_capacity_recovery::RecoveryService>,
    ) {
        let runtime = recovery::runtime(
            self.dependencies.adapter.clone(),
            self.dependencies.registry.clone(),
            self.dependencies.updates.clone(),
        );
        self.capacity_restart
            .set(std::sync::Arc::new(reconnect::RecoveryReconnect::new(
                service,
                runtime,
                self.config.holder.clone(),
            )))
            .unwrap_or_else(|_| panic!("capacity recovery restart is assembled once"));
    }

    pub(crate) fn capacity_recovery_commands(
        self: std::sync::Arc<Self>,
        service: std::sync::Arc<crate::store::agent_capacity_recovery::RecoveryService>,
    ) -> std::sync::Arc<
        dyn layer2_core::sandbox::agent_capacity_recovery::commands::CapacityRecoveryCommands,
    > {
        self.install_capacity_restart(service.clone());
        Arc::new(AuthorizedRecoveryCommands {
            service,
            worker: self,
        })
    }

    /// Background entry for an exact already-published recovery operation.
    /// The service proves fresh receipt-bound personal authority for every step;
    /// discovery metadata alone never grants this permission.
    pub(crate) async fn run_accepted_capacity_recovery(
        &self,
        service: &crate::store::agent_capacity_recovery::RecoveryService,
        request: &layer2_core::sandbox::agent_capacity_recovery::state::RecoveryRequest,
    ) -> Result<
        layer2_core::sandbox::agent_capacity_recovery::ports::CommitOutcome<
            layer2_core::sandbox::agent_capacity_recovery::state::RecoveryWork,
        >,
        layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError,
    > {
        let runtime = recovery::runtime(
            self.dependencies.adapter.clone(),
            self.dependencies.registry.clone(),
            self.dependencies.updates.clone(),
        );
        service
            .run_accepted(&runtime, request, &self.config.holder)
            .await
    }

    /// Authenticated accepted-work entry for shared composition. The caller is
    /// reauthorized by the service on every store operation; a discovery row
    /// must never be converted into a fabricated owner identity.
    pub(crate) async fn run_capacity_recovery(
        &self,
        service: &crate::store::agent_capacity_recovery::RecoveryService,
        caller: &layer2_core::Caller,
        request: &layer2_core::sandbox::agent_capacity_recovery::state::RecoveryRequest,
    ) -> Result<
        layer2_core::sandbox::agent_capacity_recovery::ports::CommitOutcome<
            layer2_core::sandbox::agent_capacity_recovery::state::RecoveryWork,
        >,
        layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError,
    > {
        let runtime = recovery::runtime(
            self.dependencies.adapter.clone(),
            self.dependencies.registry.clone(),
            self.dependencies.updates.clone(),
        );
        service
            .run_one(&runtime, caller, request, &self.config.holder)
            .await
    }
}
