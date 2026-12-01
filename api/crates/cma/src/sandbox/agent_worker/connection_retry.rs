//! Do not strand a newly claimed connection lease after known-aborted publication.
use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, ScopedCandidate, WorkScope,
};
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentWorkPublicationParents, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentWorkStep, FirstMessageRecord};

use super::support::WorkerFailure;
use super::AgentWorker;
use crate::sandbox::live_agents::{LiveAgentAttachment, LiveAgentTarget};
use crate::store::MongoSandboxStore;

const MAX_RELEASE_RETRIES: usize = 8;

/// Unknown transaction commit results do not prove that the commit aborted;
/// releasing their lease could race with a background commit. Their recovery is
/// bounded by the 150s claim cap on `PublishConnection`.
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
                match self
                    .attach_runtime_witness(store, &authority, &target, &candidate.sandbox_id, None)
                    .await
                {
                    Ok(true) => {
                        self.wake_command_scheduler(&target.agent_id);
                        Ok(true)
                    }
                    Ok(false) | Err(SandboxStoreError::Conflict) => Ok(false),
                    Err(error) => Err(error),
                }
            })
            .await
            .map_err(|_| SandboxStoreError::Conflict)?
    }

    pub(in crate::sandbox) async fn finish_connection_publication(
        &self,
        agent: Agent,
        attachment: &LiveAgentAttachment,
        parents: Option<AgentWorkPublicationParents>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        match self
            .try_finish_connection_publication(agent.clone(), attachment, parents, now)
            .await
        {
            Err(SandboxStoreError::Conflict) => {
                self.retry_connection_publication(&agent, now + started.elapsed())
                    .await
            }
            Err(error)
                if matches!(error, SandboxStoreError::Unavailable(_))
                    && !is_ambiguous_commit(&error) =>
            {
                self.retry_connection_publication_unavailable(
                    &agent,
                    &error,
                    now + started.elapsed(),
                )
                .await
            }
            // Unknown commit outcomes do not prove publication aborted and cannot
            // start a second transaction; the short claim cap bounds recovery.
            result => result,
        }
    }

    #[cfg(test)]
    pub(in crate::sandbox::agent_worker) async fn finish_interaction_step_attempt(
        &self,
        claimed: &Agent,
        result: Result<(), SandboxStoreError>,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let Err(error) = result else {
            return Ok(());
        };
        if is_ambiguous_commit(&error) {
            return Err(error);
        }
        match claimed.work.step {
            AgentWorkStep::PublishConnection => self
                .retry_connection_publication(claimed, now)
                .await
                .or(Err(error)),
            _ => Err(error),
        }
    }

    async fn retry_connection_publication(
        &self,
        claimed: &Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let failure = WorkerFailure::retryable(
            "agent_connection_publication_conflict",
            "connection publication conflicted; retrying the unchanged connection claim",
        );
        let delay = self
            .retry_decision(claimed, &failure, Duration::from_secs(1))
            .delay;
        self.retry_connection_with_failure(claimed, failure, now, delay)
            .await
    }

    async fn retry_connection_publication_unavailable(
        &self,
        claimed: &Agent,
        error: &SandboxStoreError,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let failure = WorkerFailure::retryable(
            "agent_connection_publication_unavailable",
            format!("connection publication unavailable ({error}); retrying promptly"),
        );
        let delay = self
            .retry_decision(claimed, &failure, Duration::from_secs(1))
            .delay;
        self.retry_connection_with_failure(claimed, failure, now, delay)
            .await
    }

    pub(super) async fn retry_connection_failure(
        &self,
        claimed: &Agent,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let delay = self.failure_retry_delay(claimed, &failure);
        self.retry_connection_with_failure(claimed, failure, now, delay)
            .await
    }

    async fn retry_connection_with_failure(
        &self,
        claimed: &Agent,
        failure: WorkerFailure,
        now: SystemTime,
        delay: Duration,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_RELEASE_RETRIES {
            let current = match self.dependencies.store.get_agent(&claimed.id).await {
                Ok(Some(current)) => current,
                Ok(None) => return Err(SandboxStoreError::NotFound),
                Err(SandboxStoreError::Unavailable(_)) if attempt + 1 < MAX_RELEASE_RETRIES => {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if current.work.step == AgentWorkStep::PublishConnection
                && current.work.lease.is_none()
                && current.work.attempts == claimed.work.attempts.saturating_add(1)
                && current.work.next_fence == claimed.work.next_fence
            {
                return Ok(());
            }
            let durable_at = layer2_core::seconds_from_rfc3339(&current.updated_at)
                .map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
                .ok_or_else(|| SandboxStoreError::Corrupt("invalid agent update time".into()))?;
            let at = (now + started.elapsed()).max(durable_at);
            if !same_connection_claim(claimed, &current, &self.config.holder, at)
                && !super::connection_recovery_progress::same_recovery_claim(
                    claimed,
                    &current,
                    &self.config.holder,
                    at,
                )
            {
                return Err(SandboxStoreError::Conflict);
            }
            match self
                .retry_at(current, failure.clone(), at, at + delay)
                .await
            {
                Err(SandboxStoreError::Conflict) if attempt + 1 < MAX_RELEASE_RETRIES => {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                Err(ref err @ SandboxStoreError::Unavailable(_))
                    if !is_ambiguous_commit(err) && attempt + 1 < MAX_RELEASE_RETRIES =>
                {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                result => return result,
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

pub(in crate::sandbox) fn same_connection_claim(
    claimed: &Agent,
    current: &Agent,
    holder: &str,
    now: SystemTime,
) -> bool {
    let previous_preferences = &claimed.conversation.preferences;
    let preferences = &current.conversation.preferences;
    if claimed.work.step != AgentWorkStep::PublishConnection
        || current.revision < claimed.revision
        || current.conversation.last_seq < claimed.conversation.last_seq
        || preferences.revision < previous_preferences.revision
        || (preferences.title != previous_preferences.title
            && preferences.revision == previous_preferences.revision)
        || preferences.validate().is_err()
        || current.work != claimed.work
        || current.work.lease.as_ref().is_none_or(|lease| {
            lease.holder != holder
                || lease.fence == 0
                || layer2_core::seconds_from_rfc3339(&lease.expires_at).is_none_or(|seconds| {
                    now >= SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
                })
        })
    {
        return false;
    }
    if current.conversation.first_message != claimed.conversation.first_message {
        let Some(first) = current.conversation.first_message.as_ref() else {
            return false;
        };
        if claimed.conversation.first_message.is_some()
            || FirstMessageRecord::new(&claimed.creation_key, &first.text, &first.queued_at)
                .as_ref()
                != Ok(first)
        {
            return false;
        }
    }
    // Only metadata that can legitimately arrive while the connection is
    // published is adopted (including concurrent command admission fences that
    // leave the aggregate unchanged). Work/lease, settings, target, parent
    // binding, active turn, pending operations and existing queued input stay exact.
    let mut normalized = current.clone();
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized.conversation.first_message = claimed.conversation.first_message.clone();
    normalized.conversation.preferences.title = previous_preferences.title.clone();
    normalized.conversation.preferences.revision = previous_preferences.revision;
    normalized == *claimed
}
