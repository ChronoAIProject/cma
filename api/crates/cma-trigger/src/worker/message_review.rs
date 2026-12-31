//! Continue Launches whose first message has a result by now.

use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::FirstMessageDelivery;
use layer2_core::trigger_domain::{Launch, LaunchReviewPlace, LaunchStoreError};

use crate::message_review_rules::{follow_message, walk_goes_on, MessageReview, RecordedDelivery};

use super::support::domain_error;
use super::{LaunchWorker, LaunchWorkerError};

/// The most Launches that one round reads.
const REVIEW_BATCH: u16 = 32;

impl LaunchWorker {
    /// Read one batch of Launches that wait for the result of their first
    /// message, and continue those whose message has one. Nothing is sent
    /// here. The returned place continues the walk, and none starts it again.
    // formal: core — Read one batch and pass each Launch on. | message_review_rules::walk_goes_on
    pub async fn review_first_messages(
        &self,
        after: Option<LaunchReviewPlace>,
        now: SystemTime,
    ) -> Result<Option<LaunchReviewPlace>, LaunchWorkerError> {
        let waiting = self
            .launches
            .unclear_first_messages(after.as_ref(), REVIEW_BATCH)
            .await?;
        let next = waiting
            .last()
            .filter(|_| walk_goes_on(waiting.len(), REVIEW_BATCH))
            .map(LaunchReviewPlace::of);
        for launch in waiting {
            let id = launch.id.clone();
            if let Err(error) = self.follow_first_message(launch, now).await {
                tracing::warn!(launch_id = %id, error = %error, "Launch did not follow its first message");
            }
        }
        Ok(next)
    }

    /// The Launch holds no lease, so its revision guards the write. A change
    /// by the visitor or by another server comes first.
    // formal: core — Supply the Launch's identity and the Agent's record. | message_review_rules::follow_message
    async fn follow_first_message(
        &self,
        mut launch: Launch,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        if !launch.awaits_message_result() {
            return Ok(());
        }
        let Some(id) = launch.resolution.agent.id().cloned() else {
            return Ok(());
        };
        let agent = self.resources.agent(&id).await.map_err(|failure| {
            LaunchWorkerError::Store(LaunchStoreError::Unavailable(failure.code.into()))
        })?;
        let Some(agent) = agent else {
            return Ok(());
        };
        let (Some(evidence), Some(record)) = (
            &launch.first_message_evidence,
            &agent.conversation.first_message,
        ) else {
            return Ok(());
        };
        if !follow_message(MessageReview {
            launch_owner: launch.owner.as_str(),
            agent_owner: agent.owner.as_str(),
            launch_agent: id.as_str(),
            agent: agent.id.as_str(),
            seen: evidence.recovery_generation,
            recorded: record.recovery_generation,
            delivery: recorded(record.state),
        }) {
            return Ok(());
        }
        let expected = launch.revision;
        let at = rfc3339_at(now);
        let events = launch
            .reconcile_first_message_recovery(
                &agent.id,
                record,
                rfc3339_at(now + self.config.poll_delay),
                at.clone(),
            )
            .map_err(domain_error)?;
        match self.commit(expected, launch, at, events).await {
            Ok(launch) => {
                tracing::info!(launch_id = %launch.id, delivery = ?launch.first_message, "Launch followed its first message");
                Ok(())
            }
            Err(LaunchWorkerError::Store(
                LaunchStoreError::Conflict { .. } | LaunchStoreError::NotFound,
            )) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

// formal: no decision — Copy each recorded state to the one of the same name.
fn recorded(state: FirstMessageDelivery) -> RecordedDelivery {
    match state {
        FirstMessageDelivery::Queued => RecordedDelivery::Queued,
        FirstMessageDelivery::DispatchFenced => RecordedDelivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => RecordedDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => RecordedDelivery::ExecutionObserved,
        FirstMessageDelivery::Completed => RecordedDelivery::Completed,
        FirstMessageDelivery::Failed => RecordedDelivery::Failed,
        FirstMessageDelivery::RecoveryRequired => RecordedDelivery::RecoveryRequired,
    }
}
