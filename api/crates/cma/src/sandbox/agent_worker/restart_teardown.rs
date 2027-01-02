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
        if context.sandbox.runtime.as_ref().is_none_or(|binding| {
            binding.boot_id.as_deref() != Some(pin.boot_id.as_str())
                || binding.provision_generation != Some(pin.generation)
        }) || context.worktree.revision != source.worktree_revision
            || context
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .and_then(|home| home.identity().ok())
                .as_ref()
                != Some(&pin.home_identity)
        {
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
        let remaining =
            u64::try_from(current.lease_until_ms.saturating_sub(now_ms)).unwrap_or_default();
        if remaining == 0 {
            return Ok(Outcome::AwaitingQuiescence);
        }
        let reply = match tokio::time::timeout(
            Duration::from_millis(remaining).min(self.config.open_timeout),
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
