//! Reconcile the exact Open on the runtime named by the admitted restart.
use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRestartSource, AgentRuntimeLineage, SandboxStoreError},
    Agent,
};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentSlot};

use super::{restart::confirmed_control_lease, support::AgentContext, AgentWorker};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::{
    Outcome, RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};

use cma_operation_runner::fenced_timeout::restart_agent_rules::restart_skew_ms;

pub(super) fn runtime_identity(value: &AgentRuntimeLineage) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: value.sandbox_id.to_string(),
        generation: value.generation,
        home_identity: value.home_identity.clone(),
        boot_id: value.boot_id.clone(),
    }
}

impl AgentWorker {
    // formal: blocked — Reserve rollback at the server cutoff and run only the retained lease. | async Store and clock | Retry the deadline reservation once within the proved skew window, then execute only after Applied supplies the reserved lease. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_restart_45s_late_open_cannot_publish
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
        if outcome == TransitionOutcome::Superseded && cause == RollbackCause::Deadline {
            let server_now = store.sandbox_phases("restarting").server_time_ms().await?;
            let cutoff_ms = lease
                .deadline_at_ms
                .saturating_sub(RESTART_AGENT_ROLLBACK_HEADROOM_MS);
            if let Some(wait_ms) = restart_skew_ms(cutoff_ms, server_now) {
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

    // formal: blocked — Stop the reserved Restart receiver and settle its physical receipt. | async Store and runtime calls | The rollback_runtime, stop_wait_ms and rollback_stop_reply rules select the receiver and result before the existing exact receipt validation and live custody read. | sandbox::agent_worker_tests::cleanup_scheduling_tests::durable_control_tests::boundaries::c5_restart_45s_late_open_cannot_publish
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
        use cma_operation_runner::fenced_timeout::{
            restart_receiver_rules::{
                restart_observed_value, rollback_runtime, rollback_stop_reply, RollbackRuntimeStep,
                RollbackStopAction,
            },
            stop_agent_rules::{stop_wait_ms, StopReply},
        };
        let runtime = context
            .sandbox
            .runtime
            .as_ref()
            .map(|binding| (binding.boot_id.as_deref(), binding.provision_generation));
        if !matches!(
            rollback_runtime(
                &pin.boot_id,
                pin.generation,
                source.worktree_revision,
                runtime,
                context.worktree.revision,
                &pin.home_identity,
                None,
            ),
            RollbackRuntimeStep::ReadHome
        ) {
            return Ok(Outcome::Superseded);
        }
        let home = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| restart_observed_value(home.identity()));
        if !matches!(
            rollback_runtime(
                &pin.boot_id,
                pin.generation,
                source.worktree_revision,
                runtime,
                context.worktree.revision,
                &pin.home_identity,
                Some(home.as_deref()),
            ),
            RollbackRuntimeStep::Proceed
        ) {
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
        let authority_fence =
            cma_operation_runner::fenced_timeout::restart_custody_rules::restart_rollback_fence(
                lease.op_fence,
            )
            .ok_or(SandboxStoreError::Conflict)?;
        let request = FencedRequest::new_v4(
            authority_fence,
            StopAgentPayload {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_rollback_stop")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: pin,
                workspace_id: Some(agent.workspace_id.to_string()),
            },
        );
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        let Some(remaining) =
            stop_wait_ms(false, now_ms, lease.deadline_at_ms, current.lease_until_ms)
        else {
            return Ok(Outcome::AwaitingQuiescence);
        };
        let returned = match tokio::time::timeout(
            Duration::from_millis(remaining).min(self.config.open_timeout),
            self.dependencies
                .adapter
                .stop_agent(&context.runtime, &request),
        )
        .await
        {
            Ok(Ok(reply)) => StopReply::Accepted(reply),
            Ok(Err(AdapterError::StaleFence { .. })) => StopReply::StaleFence,
            Ok(Err(error)) => StopReply::Failed(error),
            Err(_) => StopReply::TimedOut,
        };
        let reply = match rollback_stop_reply(returned) {
            RollbackStopAction::Validate(reply) => reply,
            RollbackStopAction::Stale => return Ok(Outcome::StaleFence),
            RollbackStopAction::WarnFailure(error) => {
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
            RollbackStopAction::WarnTimeout => {
                tracing::warn!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    op_fence = lease.op_fence,
                    "Restart rollback Stop timed out"
                );
                return Ok(Outcome::AwaitingQuiescence);
            }
            RollbackStopAction::Pending => return Ok(Outcome::AwaitingQuiescence),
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
