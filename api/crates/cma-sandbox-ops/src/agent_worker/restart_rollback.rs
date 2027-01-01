//! Reconcile the exact Open on the runtime named by the admitted restart.
use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_sandbox_ops::agent_worker::{
    restart_request::{restart_rollback_request, rollback_target_matches, runtime_identity},
    restart_rules::{
        restart_reservation_retry, restart_stop_window, RestartReservationRetry, RestartStopWindow,
    },
};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRestartSource, SandboxStoreError},
    Agent,
};
use layer3_adapter::AdapterError;

use super::{restart::confirmed_control_lease, support::AgentContext, AgentWorker};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::{
    Outcome, RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};

impl AgentWorker {
    pub(super) async fn reserve_and_run_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
        existing: Option<(&AgentContext, &AgentRestartSource)>,
    ) -> Result<Outcome, SandboxStoreError> {
        let (mut outcome, mut rollback_lease) = store
            .reserve_scoped_restart_rollback_lease(agent, lease, Some(cause))
            .await?;
        let retry = |clock| {
            restart_reservation_retry(
                cause,
                outcome == TransitionOutcome::Superseded,
                lease.deadline_at_ms,
                RESTART_AGENT_ROLLBACK_HEADROOM_MS,
                clock,
            )
        };
        if retry(None) == RestartReservationRetry::ReadStoreClock {
            let server_now = store.sandbox_phases("restarting").server_time_ms().await?;
            if let RestartReservationRetry::Wait(wait_ms) = retry(Some(server_now)) {
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                (outcome, rollback_lease) = store
                    .reserve_scoped_restart_rollback_lease(agent, lease, Some(cause))
                    .await?;
            }
        }
        let rollback_lease = match outcome {
            TransitionOutcome::Applied => rollback_lease.ok_or(SandboxStoreError::Conflict)?,
            TransitionOutcome::StaleFence => return Ok(Outcome::StaleFence),
            TransitionOutcome::Superseded => return Ok(Outcome::Superseded),
        };
        let mut rolling_back = agent.clone();
        rolling_back.hydrate_operation_lease(Some(rollback_lease.clone()));
        self.execute_scoped_restart_rollback(store, &rolling_back, &rollback_lease, existing, false)
            .await
    }

    pub(super) async fn run_scoped_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Outcome, SandboxStoreError> {
        self.execute_scoped_restart_rollback(store, agent, lease, None, true)
            .await
    }

    async fn execute_scoped_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
        existing: Option<(&AgentContext, &AgentRestartSource)>,
        needs_reservation: bool,
    ) -> Result<Outcome, SandboxStoreError> {
        let tracked = match self.track_control_lease(agent, lease) {
            Ok(tracked) => tracked,
            Err(()) => return Ok(Outcome::StaleFence),
        };
        let loaded_source;
        let loaded_context;
        let (context, source) = match existing {
            Some(pair) => pair,
            None => {
                loaded_source = store.scoped_restart_source(agent, lease).await?;
                loaded_context = self
                    .context(agent)
                    .await
                    .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))?;
                (&loaded_context, &loaded_source)
            }
        };
        let pin = runtime_identity(source.runtime());
        if !rollback_target_matches(&context.sandbox, context.worktree.revision, source, &pin) {
            return Ok(Outcome::Superseded);
        }
        if needs_reservation {
            let current = confirmed_control_lease(tracked.as_deref(), lease)?;
            match store
                .reserve_scoped_restart_rollback(agent, &current, None)
                .await?
            {
                TransitionOutcome::Applied => {}
                TransitionOutcome::StaleFence => return Ok(Outcome::StaleFence),
                TransitionOutcome::Superseded => return Ok(Outcome::Superseded),
            }
        }
        let request = restart_rollback_request(agent, lease, pin)?;
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        let timeout = match restart_stop_window(
            current.lease_until_ms,
            now_ms,
            self.config.open_timeout.as_nanos(),
        ) {
            RestartStopWindow::AwaitQuiescence => return Ok(Outcome::AwaitingQuiescence),
            RestartStopWindow::Custody(ms) => Duration::from_millis(ms),
            RestartStopWindow::Configured => self.config.open_timeout,
        };
        let reply = match tokio::time::timeout(
            timeout,
            self.dependencies
                .adapter
                .stop_agent(&context.runtime, &request),
        )
        .await
        {
            Ok(Ok(reply)) => reply,
            Ok(Err(AdapterError::StaleFence { .. })) => return Ok(Outcome::StaleFence),
            Ok(Err(error)) => {
                let failure = super::support::adapter_failure(error);
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    retryable = failure.is_retryable(),
                    error = %failure,
                    "Restart rollback Stop remains pending"
                );
                return Ok(Outcome::AwaitingQuiescence);
            }
            Err(_) => {
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    "Restart rollback Stop timed out"
                );
                return Ok(Outcome::AwaitingQuiescence);
            }
        };
        let acknowledgement = DurableAgentControlReceipt::stop(&request, reply)
            .map_err(|_| SandboxStoreError::Unavailable("agent_runtime_rejected".into()))?;
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        let result = store
            .finish_scoped_restart_rollback(
                agent,
                &current,
                &acknowledgement,
                &layer2_core::now_rfc3339(),
            )
            .await?;
        Ok(match result {
            TransitionOutcome::Applied => Outcome::RolledBack,
            TransitionOutcome::StaleFence => Outcome::StaleFence,
            TransitionOutcome::Superseded => Outcome::Superseded,
        })
    }
}
