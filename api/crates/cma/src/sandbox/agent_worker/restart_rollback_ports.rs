//! Bind Restart rollback to the scoped Store and private physical receipt.
use std::{sync::Arc, time::SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, Outcome, RollbackCause};
use cma_sandbox_ops::agent_worker::restart_rollback::{
    execute_restart_rollback, reserve_restart_rollback, RestartRollbackPort,
};
use layer2_core::{
    agent_ownership::TrackedLifecycleLease,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentRestartSource, SandboxStoreError},
        Agent,
    },
};
use layer3_adapter::{
    wire::v4::{StopAgentRequest, StopAgentResponse},
    AdapterError, RuntimeHandle,
};

use cma_sandbox_ops::agent_worker::control_custody::{confirmed_control_lease, track_control_lease};
use super::{support::AgentContext, AgentWorker};
use crate::{sandbox::agent_process_proof::DurableAgentControlReceipt, store::MongoSandboxStore};

struct RollbackEffects<'a> {
    worker: &'a AgentWorker,
    store: &'a MongoSandboxStore,
}

impl AgentWorker {
    // formal: core — Supply the concrete rollback effects and the original numbered reservation inputs. | cma_sandbox_ops::agent_worker::restart_rollback::reserve_restart_rollback
    pub(super) async fn reserve_and_run_restart_rollback(
        &self,
        store: &MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
        existing: Option<(&AgentContext, &AgentRestartSource)>,
    ) -> Result<Outcome, SandboxStoreError> {
        reserve_restart_rollback(
            &RollbackEffects {
                worker: self,
                store,
            },
            agent,
            lease,
            cause,
            existing,
            self.config.open_timeout,
        )
        .await
    }

    // formal: core — Walk the established rollback with its original custody and a fresh source read. | cma_sandbox_ops::agent_worker::restart_rollback::execute_restart_rollback
    pub(super) async fn run_scoped_restart_rollback(
        &self,
        store: &MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Outcome, SandboxStoreError> {
        execute_restart_rollback(
            &RollbackEffects {
                worker: self,
                store,
            },
            agent,
            lease,
            None,
            true,
            self.config.open_timeout,
        )
        .await
    }
}

#[async_trait::async_trait]
impl RestartRollbackPort for RollbackEffects<'_> {
    type Receipt = DurableAgentControlReceipt;

    // formal: blocked — Keep the numbered Agent, lease and cause on the existing MongoDB reservation. | MongoDB write and transition | confirmed_transition | restart_rollback_ports::transition_keeps_the_original_confirmation
    async fn reserve(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<Option<ActiveOpLease>>, SandboxStoreError> {
        self.store
            .reserve_scoped_restart_rollback_lease(agent, lease, cause)
            .await
            .map(|(result, lease)| confirmed_transition(result, lease))
    }

    // formal: blocked — Read the original restarting collection clock when Ops requests the skew sample. | MongoDB server clock | restart_reservation_retry | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    async fn server_now(&self) -> Result<i64, SandboxStoreError> {
        self.store
            .sandbox_phases("restarting")
            .server_time_ms()
            .await
    }

    // formal: blocked — Track the original Agent and its lease through the application ownership coordinator. | live ownership coordinator | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    fn track(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()> {
        track_control_lease(
            self.worker.config.ownership.as_deref(), &agent.id, agent.status, lease,
        )
    }

    // formal: blocked — Load the recorded Restart source on the original Agent and lease. | MongoDB read | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    async fn source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        self.store.scoped_restart_source(agent, lease).await
    }

    // formal: blocked — Load the current Agent context with the original Store error translation. | Agent context reads | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    async fn context(&self, agent: &Agent) -> Result<AgentContext, SandboxStoreError> {
        self.worker
            .context(agent)
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))
    }

    // formal: blocked — Read the same wall clock in signed Unix milliseconds. | SystemTime clock | restart_stop_window | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    fn wall_now(&self) -> Result<i64, SandboxStoreError> {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)
    }

    // formal: blocked — Read the original tracked lease through the current ownership watch. | live ownership watch | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    fn confirm(
        &self,
        tracked: Option<&TrackedLifecycleLease>,
        lease: &ActiveOpLease,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        confirmed_control_lease(tracked, lease)
    }

    // formal: blocked — Send the exact numbered Stop request to the original runtime. | Adapter future | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    async fn stop(
        &self,
        runtime: &RuntimeHandle,
        request: &StopAgentRequest,
    ) -> layer3_adapter::Result<StopAgentResponse> {
        self.worker
            .dependencies
            .adapter
            .stop_agent(runtime, request)
            .await
    }

    // formal: blocked — Render the existing provider refusal or timeout diagnostic. | Adapter error and tracing | restart_rollback_stop_result | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    fn note_waiting(&self, agent: &Agent, lease: &ActiveOpLease, error: Option<AdapterError>) {
        if let Some(error) = error {
            let failure = super::support::adapter_failure(error);
            tracing::warn!(
                agent_id = %agent.id,
                operation_id = %lease.op_id,
                op_fence = lease.op_fence,
                retryable = failure.is_retryable(),
                error = %failure,
                "Restart rollback Stop remains pending"
            );
        } else {
            tracing::warn!(
                agent_id = %agent.id,
                operation_id = %lease.op_id,
                op_fence = lease.op_fence,
                "Restart rollback Stop timed out"
            );
        }
    }

    // formal: blocked — Construct the private Stop acknowledgement from the original request and exact reply. | private durable Stop receipt | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
    fn prove(
        &self,
        request: &StopAgentRequest,
        reply: StopAgentResponse,
    ) -> Result<Self::Receipt, SandboxStoreError> {
        DurableAgentControlReceipt::stop(request, reply)
            .map_err(|_| SandboxStoreError::Unavailable("agent_runtime_rejected".into()))
    }

    // formal: blocked — Finish on the renewed lease with the same private receipt and exact Store confirmation. | MongoDB write and wall clock | confirmed_transition | restart_rollback_ports::transition_keeps_the_original_confirmation
    async fn finish(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        receipt: &Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.store
            .finish_scoped_restart_rollback(agent, lease, receipt, &layer2_core::now_rfc3339())
            .await
            .map(|result| confirmed_transition(result, ()))
    }
}

// formal: blocked — Bind every actual Mongo transition to its exact Runner custody tag. | Mongo TransitionOutcome and Runner Confirmed | cma_sandbox_ops::agent_worker::restart_rules::restart_rollback_reservation | restart_rollback_ports::transition_keeps_the_original_confirmation
pub(super) fn confirmed_transition<T>(result: TransitionOutcome, value: T) -> Confirmed<T> {
    match result {
        TransitionOutcome::Applied => Confirmed::Applied(value),
        TransitionOutcome::Superseded => Confirmed::Superseded,
        TransitionOutcome::StaleFence => Confirmed::StaleFence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_keeps_the_original_confirmation() {
        assert_eq!(
            confirmed_transition(TransitionOutcome::Applied, Some(9)),
            Confirmed::Applied(Some(9))
        );
        assert_eq!(
            confirmed_transition(TransitionOutcome::Applied, None::<u8>),
            Confirmed::Applied(None)
        );
        assert_eq!(
            confirmed_transition(TransitionOutcome::Superseded, Some(9)),
            Confirmed::Superseded
        );
        assert_eq!(
            confirmed_transition(TransitionOutcome::StaleFence, Some(9)),
            Confirmed::StaleFence
        );
    }
}
