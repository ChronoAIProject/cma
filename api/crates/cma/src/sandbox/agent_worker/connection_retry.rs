//! Recover an authenticated retained connection under the routed Agent owner.
use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, ScopedCandidate, WorkScope,
};
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError};

use super::startup_support::AttachmentFailure;
use super::AgentWorker;
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::agent_failure_pacing::{
    ConnectionRetryAdmission, ConnectionRetryObservation, ConnectionRetryRefusal,
};
use crate::store::MongoSandboxStore;

/// Unknown transaction commit results do not prove that the commit aborted;
/// an uncertain outcome must reach the owning operation's durable readback.
pub(super) fn is_ambiguous_commit(error: &SandboxStoreError) -> bool {
    matches!(
        error,
        SandboxStoreError::Unavailable(detail)
            if detail.contains("ambiguous commit")
                || detail.contains("remained unknown")
                || detail.contains("unknown commit")
    )
}

/// Brief bounded backoff (25ms..150ms) to absorb transient store unavailability
/// or write conflicts from concurrent command admissions (`agent_command_admission_fence`).
pub(super) fn publication_retry_backoff(attempt: usize) -> Duration {
    Duration::from_millis(((attempt as u64 + 1) * 25).min(150))
}

impl AgentWorker {
    pub(super) async fn reconcile_retained_connection(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    ) -> Result<bool, SandboxStoreError> {
        let observed = &candidate.id;
        if !scope.accepts(candidate)
            || observed.sandbox_id != candidate.sandbox_id
            || !observed.recovery_eligible
            || self
                .dependencies
                .store
                .agent_inspection_parked(&observed.agent_id)
                .await?
        {
            return Ok(false);
        }
        let placement = AgentPlacementTarget {
            agent_id: observed.agent_id.clone(),
            sandbox_id: candidate.sandbox_id.clone(),
        };
        // The routed sweep has already acquired the exact placement. Never
        // substitute a fresh epoch for a stale or differently scoped execution.
        let authority = match execution_authority() {
            Some(authority) => authority,
            None => {
                let coordinator = self
                    .config
                    .ownership
                    .as_ref()
                    .ok_or(SandboxStoreError::Conflict)?;
                let Some(authority) = coordinator
                    .acquire_target(&placement)
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                else {
                    return Ok(false);
                };
                authority
            }
        };
        if authority.placement_target() != Some(&placement)
            || authority.token.agent_id != observed.agent_id
            || authority.token.instance_id != scope.member_instance_id
            || authority.token.protocol != scope.protocol
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent recovery receiver has different placement",
            ));
        }
        if !authority.is_current() {
            return Ok(false);
        }
        let target = LiveAgentTarget {
            agent_id: observed.agent_id.clone(),
            conversation_id: observed.conversation_id.clone(),
            runtime_generation: observed.runtime_generation,
        };
        authority
            .run(async {
                let attempt_started = tokio::time::Instant::now();
                let now = SystemTime::now();
                let ConnectionRetryAdmission::Due(retry) =
                    store.admit_connection_retry(observed, now).await?
                else {
                    return Ok(false);
                };
                if self.config.parent_not_ready_pacing_enabled && !retry.parents_ready {
                    if authority.is_current() {
                        self.record_retained_refusal(
                            store,
                            &retry,
                            ConnectionRetryRefusal::ParentNotReady,
                            now + attempt_started.elapsed(),
                        )
                        .await?;
                    }
                    return Ok(false);
                }
                match self
                    .attach_runtime_witness(store, &authority, &target, &candidate.sandbox_id, None)
                    .await
                {
                    Ok(installed) => {
                        if installed {
                            self.wake_command_scheduler(&target.agent_id);
                        }
                        if authority.is_current() {
                            if let Err(error) = store.clear_connection_retry(&retry).await {
                                tracing::debug!(agent_id = %target.agent_id, %error, "Clearing retained connection retry evidence failed");
                            }
                        }
                        Ok(installed)
                    }
                    Err(AttachmentFailure::Store(SandboxStoreError::Conflict)) => Ok(false),
                    Err(AttachmentFailure::InspectionUnavailable(_)) if authority.is_current() => {
                        self.record_retained_refusal(
                            store,
                            &retry,
                            ConnectionRetryRefusal::RuntimeUnavailable,
                            now + attempt_started.elapsed(),
                        )
                        .await?;
                        Ok(false)
                    }
                    Err(error) => Err(error.into()),
                }
            })
            .await
            .map_err(|_| SandboxStoreError::Conflict)?
    }

    async fn record_retained_refusal(
        &self,
        store: &MongoSandboxStore,
        observation: &ConnectionRetryObservation,
        refusal: ConnectionRetryRefusal,
        completed_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        store
            .record_connection_retry(observation, refusal, completed_at, self.config.retry_delay)
            .await
            .map(|_| ())
    }
}
