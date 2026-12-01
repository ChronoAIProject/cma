//! Reconcile the exact Open on the runtime named by the admitted restart.
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::{
    store::{AgentRuntimeLineage, SandboxStoreError},
    Agent,
};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentSlot};

use super::AgentWorker;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;

pub(super) fn runtime_identity(value: &AgentRuntimeLineage) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: value.sandbox_id.to_string(),
        generation: value.generation,
        home_identity: value.home_identity.clone(),
        boot_id: value.boot_id.clone(),
    }
}

impl AgentWorker {
    pub(super) async fn run_scoped_restart_rollback(
        &self,
        store: &crate::store::MongoSandboxStore,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<crate::sandbox::worker::fenced_timeout::Outcome, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::Outcome;
        use cma_am_mongo_primitives::guarded::TransitionOutcome;

        let source = store.scoped_restart_source(agent, lease).await?;
        let context = self
            .context(agent)
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))?;
        let pin = runtime_identity(&source.stop.runtime);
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
        match store
            .reserve_scoped_restart_rollback(agent, lease, None)
            .await?
        {
            TransitionOutcome::Applied => {}
            TransitionOutcome::StaleFence => return Ok(Outcome::StaleFence),
            TransitionOutcome::Superseded => return Ok(Outcome::Superseded),
        }
        let authority_fence = lease
            .op_fence
            .checked_add(1)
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
        let remaining =
            u64::try_from(lease.lease_until_ms.saturating_sub(now_ms)).unwrap_or_default();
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
                tracing::debug!(
                    agent_id = %agent.id,
                    operation_id = %lease.op_id,
                    retryable = failure.is_retryable(),
                    "Restart rollback Stop remains pending"
                );
                return Ok(Outcome::AwaitingQuiescence);
            }
            Err(_) => return Ok(Outcome::AwaitingQuiescence),
        };
        let acknowledgement = DurableAgentControlReceipt::stop(&request, reply)
            .map_err(|_| SandboxStoreError::Unavailable("agent_runtime_rejected".into()))?;
        let result = store
            .finish_scoped_restart_rollback(
                agent,
                lease,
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
