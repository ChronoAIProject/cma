//! Continue Launches whose first message has a result by now.

use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::FirstMessageDelivery;
use layer2_core::trigger_domain::{LaunchReview, LaunchReviewPlace, LaunchStoreError};
use tokio::time::timeout;

use crate::message_review_rules::{follow_message, walk_goes_on, MessageReview, RecordedDelivery};

use super::support::domain_error;
use super::{LaunchWorker, LaunchWorkerError};

/// The most Launches that one round passes.
const REVIEW_BATCH: u16 = 16;
/// The time for the list of one round. A slower one ends the round as an error,
/// and the next round starts at the same place.
const LIST_LIMIT: Duration = Duration::from_secs(30);
/// The time for one Launch, from its first read to its write. A slower one is
/// passed, and the next walk reads it again. A full batch takes 40 seconds.
const FOLLOW_LIMIT: Duration = Duration::from_millis(2_500);

impl LaunchWorker {
    /// Read one batch of Launches that wait for the result of their first
    /// message, and continue those whose message has one. Nothing is sent
    /// here. A Launch that is slow or cannot be used does not hold up the
    /// others. The returned place continues the walk, and none starts it again.
    // formal: core — Pass one batch, each Launch within its own time. | message_review_rules::walk_goes_on
    pub async fn review_first_messages(
        &self,
        after: Option<LaunchReviewPlace>,
        now: SystemTime,
    ) -> Result<Option<LaunchReviewPlace>, LaunchWorkerError> {
        let list = self
            .launches
            .unclear_first_messages(after.as_ref(), REVIEW_BATCH);
        let waiting = timeout(LIST_LIMIT, list).await.unwrap_or_else(|_| {
            Err(LaunchStoreError::Unavailable(
                "message list deadline".into(),
            ))
        })?;
        for review in &waiting {
            let followed = timeout(FOLLOW_LIMIT, self.follow_first_message(review, now))
                .await
                .unwrap_or_else(|_| {
                    Err(LaunchWorkerError::Store(LaunchStoreError::Unavailable(
                        "message review deadline".into(),
                    )))
                });
            if let Err(error) = followed {
                tracing::warn!(launch_id = %review.place.id, error = %error, "Launch did not follow its first message");
            }
        }
        let more = walk_goes_on(waiting.len(), REVIEW_BATCH);
        Ok(waiting
            .into_iter()
            .last()
            .map(|last| last.place)
            .filter(|_| more))
    }

    /// The Launch holds no lease, so its revision guards the write. A change
    /// by the visitor or by another server comes first.
    // formal: core — Supply the Launch's identity and the Agent's record. | message_review_rules::follow_message
    async fn follow_first_message(
        &self,
        review: &LaunchReview,
        now: SystemTime,
    ) -> Result<(), LaunchWorkerError> {
        let read = self.launches.launch(&review.place.id, &review.owner);
        let Some(mut launch) = read.await? else {
            return Ok(());
        };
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
            delivery: RecordedDelivery::from(record.state),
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

impl From<FirstMessageDelivery> for RecordedDelivery {
    // formal: blocked — The external layer2_core::sandbox::FirstMessageDelivery enum is outside the proof inputs. | message_review_cases::first_message_delivery_preserves_every_layer_two_state
    fn from(state: FirstMessageDelivery) -> Self {
        match state {
            FirstMessageDelivery::Queued => Self::Queued,
            FirstMessageDelivery::DispatchFenced => Self::DispatchFenced,
            FirstMessageDelivery::WriteConfirmed => Self::WriteConfirmed,
            FirstMessageDelivery::ExecutionObserved => Self::ExecutionObserved,
            FirstMessageDelivery::Completed => Self::Completed,
            FirstMessageDelivery::Failed => Self::Failed,
            FirstMessageDelivery::RecoveryRequired => Self::RecoveryRequired,
        }
    }
}
