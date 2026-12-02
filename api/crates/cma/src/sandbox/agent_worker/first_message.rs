use std::time::{Duration, SystemTime};

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentOperationError, AgentStatus, AgentWorkAuthority, AgentWorkStep,
    FirstMessageDelivery, FirstMessageDispatchOutcome,
};
use layer2_core::seconds_from_rfc3339;

use crate::sandbox::live_agents::LiveAgentAttachment;

use super::connection_retry::{is_ambiguous_commit, publication_retry_backoff};
use super::startup_support::{live_target, registry_failure};
use super::support::{claimed_fence, WorkerFailure};
use super::AgentWorker;

const MAX_DISPATCH_RELEASE_RETRIES: usize = 8;

impl AgentWorker {
    pub(in crate::sandbox) async fn dispatch_first_message(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let attachment = match self.ensure_dispatch_connection(&agent).await {
            Ok(attachment) => attachment,
            Err(failure) => {
                return self
                    .retry_dispatch_failure(&agent, failure, now + started.elapsed(), None)
                    .await;
            }
        };
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let authority =
            AgentWorkAuthority::new(self.config.holder.clone(), fence).map_err(dispatch_error)?;
        let outcome = self
            .dependencies
            .operations
            .dispatch_queued_first_message(&agent.id, authority.clone())
            .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(
                error @ (AgentOperationError::Conflict
                | AgentOperationError::CheckpointInProgress
                | AgentOperationError::Unavailable(_)
                | AgentOperationError::RuntimeUnavailable(_)
                | AgentOperationError::OutcomeUnavailable(_)),
            ) => {
                let store_error = dispatch_error(error);
                if is_ambiguous_commit(&store_error) {
                    return Err(store_error);
                }
                return self
                    .retry_unadmitted_first_message(&agent, &authority, now + started.elapsed())
                    .await
                    .or(Err(store_error));
            }
            Err(error) => return Err(dispatch_error(error)),
        };
        match outcome {
            FirstMessageDispatchOutcome::CommonCommand(_)
            | FirstMessageDispatchOutcome::NotConfigured
            | FirstMessageDispatchOutcome::Accepted(_)
            | FirstMessageDispatchOutcome::RecoveryRequired(_) => {
                match self
                    .retry_dispatch_publication(
                        &agent,
                        &outcome,
                        now + started.elapsed(),
                        |current, at| async move {
                            self.finish_dispatch_publication(current, at).await
                        },
                    )
                    .await
                {
                    Ok(()) => {
                        // The stream-loss callback cannot schedule recovery while
                        // this dispatch owns the work lease. Recheck the same
                        // attachment after the confirmed release.
                        self.dependencies
                            .registry
                            .recover_after_work(&attachment, agent.work.next_fence)
                            .await;
                        Ok(())
                    }
                    Err(error) if is_ambiguous_commit(&error) => Err(error),
                    Err(error) => self
                        .release_stranded_dispatch_claim(&agent, now + started.elapsed())
                        .await
                        .or(Err(error)),
                }
            }
            FirstMessageDispatchOutcome::Retryable(_) => {
                self.retry_dispatch_failure(
                    &agent,
                    WorkerFailure::retryable(
                        "agent_first_message_pre_write_failure",
                        "the runtime writer rejected the first message before queue admission",
                    ),
                    now + started.elapsed(),
                    Some(Duration::from_secs(1)),
                )
                .await
            }
            FirstMessageDispatchOutcome::InProgress(_) => Ok(()),
        }
    }

    pub(super) async fn release_stranded_dispatch_claim(
        &self,
        claimed: &Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let failure = WorkerFailure::retryable(
            "agent_first_message_publication_retry",
            "first-message work exited with a retryable error; rescheduling promptly",
        );
        self.retry_dispatch_failure(claimed, failure, now, Some(Duration::from_secs(1)))
            .await
    }

    async fn retry_dispatch_failure(
        &self,
        claimed: &Agent,
        failure: WorkerFailure,
        now: SystemTime,
        base_delay: Option<Duration>,
    ) -> Result<(), SandboxStoreError> {
        let fence = claimed_fence(claimed, &self.config.holder)?;
        let authority =
            AgentWorkAuthority::new(self.config.holder.clone(), fence).map_err(dispatch_error)?;
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_DISPATCH_RELEASE_RETRIES {
            let current = match self.dependencies.store.get_agent(&claimed.id).await {
                Ok(Some(current)) => current,
                Ok(None) => return Err(SandboxStoreError::NotFound),
                Err(SandboxStoreError::Unavailable(_))
                    if attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES =>
                {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if current.work.step == AgentWorkStep::DispatchFirstMessage
                && current.work.lease.is_none()
                && current.work.attempts == claimed.work.attempts.saturating_add(1)
                && current.work.next_fence == claimed.work.next_fence
            {
                return Ok(());
            }
            if current.work.step != AgentWorkStep::DispatchFirstMessage
                || !current.work.owns(&authority.holder, authority.fence)
                || current.work != claimed.work
            {
                return Err(SandboxStoreError::Conflict);
            }
            let at = publication_time(now + started.elapsed(), &current)?;
            if current
                .work
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at <= layer2_core::rfc3339_at(at))
            {
                return Err(SandboxStoreError::Conflict);
            }
            // Never release a live DispatchFenced lease prematurely; its 150s
            // cap bounds recovery without risking premature RecoveryRequired.
            if current
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|record| record.state == FirstMessageDelivery::DispatchFenced)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let delay = match base_delay {
                Some(base) => self.retry_decision(&current, &failure, base).delay,
                None => self.failure_retry_delay(&current, &failure),
            };
            match self
                .retry_at(current, failure.clone(), at, at + delay)
                .await
            {
                Err(SandboxStoreError::Conflict) if attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES => {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                Err(ref err @ SandboxStoreError::Unavailable(_))
                    if !is_ambiguous_commit(err) && attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES =>
                {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                result => return result,
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn retry_unadmitted_first_message(
        &self,
        original: &Agent,
        authority: &AgentWorkAuthority,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_DISPATCH_RELEASE_RETRIES {
            // This retries only releasing the unadmitted work lease. Each fresh
            // observation must still prove the same queued prompt and fence;
            // it never repeats dispatch or overwrites concurrent metadata.
            let current = match self.current_dispatch(original, authority).await {
                Ok(current) => current,
                Err(SandboxStoreError::Unavailable(_))
                    if attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES =>
                {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let at = publication_time(now + started.elapsed(), &current)?;
            if current.status != AgentStatus::Ready
                || current.requested_stop_reason.is_some()
                || current.deleted_at.is_some()
                || current.conversation.active_turn.is_some()
                || current.conversation.first_message != original.conversation.first_message
                || current.conversation.conversation_id != original.conversation.conversation_id
                || current.conversation.runtime_generation
                    != original.conversation.runtime_generation
                || current.work != original.work
                || current
                    .work
                    .lease
                    .as_ref()
                    .is_none_or(|lease| lease.expires_at <= layer2_core::rfc3339_at(at))
                || !current
                    .conversation
                    .first_message
                    .as_ref()
                    .is_some_and(|record| record.state == FirstMessageDelivery::Queued)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let failure = WorkerFailure::retryable(
                "agent_first_message_admission_conflict",
                "first-message admission conflicted before dispatch; retrying fresh state",
            );
            let delay = self
                .retry_decision(&current, &failure, Duration::from_secs(1))
                .delay;
            match self.retry_at(current, failure, at, at + delay).await {
                Err(SandboxStoreError::Conflict) if attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES => {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                Err(ref err @ SandboxStoreError::Unavailable(_))
                    if !is_ambiguous_commit(err) && attempt + 1 < MAX_DISPATCH_RELEASE_RETRIES =>
                {
                    tokio::time::sleep(publication_retry_backoff(attempt)).await;
                }
                result => return result,
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn ensure_dispatch_connection(
        &self,
        agent: &Agent,
    ) -> Result<LiveAgentAttachment, WorkerFailure> {
        let target = live_target(agent)?;
        if let Some(attachment) = self.dependencies.registry.published_attachment(&target) {
            return Ok(attachment);
        }
        let context = self.connection_context(agent).await?;
        let attachment = self.reattach(agent, &context, &target).await?;
        if let Err(error) = self.dependencies.registry.publish_and_activate(&attachment) {
            self.dependencies.registry.rollback(&attachment);
            return Err(registry_failure(error));
        }
        Ok(attachment)
    }

    async fn current_dispatch(
        &self,
        original: &Agent,
        authority: &AgentWorkAuthority,
    ) -> Result<Agent, SandboxStoreError> {
        let current = self
            .dependencies
            .store
            .get_agent(&original.id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if current.work.step != AgentWorkStep::DispatchFirstMessage
            || !current.work.owns(&authority.holder, authority.fence)
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(current)
    }
}

fn publication_time(now: SystemTime, current: &Agent) -> Result<SystemTime, SandboxStoreError> {
    let seconds = seconds_from_rfc3339(&current.updated_at)
        .ok_or_else(|| SandboxStoreError::Corrupt("agent update timestamp is invalid".into()))?;
    let durable = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    Ok(std::cmp::max(now, durable))
}

fn dispatch_error(error: AgentOperationError) -> SandboxStoreError {
    match error {
        AgentOperationError::NotFound => SandboxStoreError::NotFound,
        AgentOperationError::StaleWorkAuthority
        | AgentOperationError::Conflict
        | AgentOperationError::CheckpointInProgress => SandboxStoreError::Conflict,
        AgentOperationError::LogCapacityExceeded => SandboxStoreError::AgentLogCapacityExceeded,
        AgentOperationError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        AgentOperationError::Unavailable(detail)
        | AgentOperationError::RuntimeUnavailable(detail)
        | AgentOperationError::OutcomeUnavailable(detail) => SandboxStoreError::Unavailable(detail),
        unexpected => SandboxStoreError::Corrupt(format!(
            "first-message dispatcher returned an invalid lifecycle outcome: {unexpected}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_busy_preserves_durable_first_message_retry() {
        assert_eq!(
            dispatch_error(AgentOperationError::CheckpointInProgress),
            SandboxStoreError::Conflict
        );
    }
}
