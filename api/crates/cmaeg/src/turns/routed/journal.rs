#[path = "journal_claim.rs"]
mod claim;
#[path = "journal_completion.rs"]
mod completion;
#[path = "journal_guard.rs"]
mod guard;
#[path = "journal_insert.rs"]
mod insert;
pub(super) use guard::VerifiedState;

#[cfg(test)]
#[path = "journal_renewal_tests.rs"]
mod renewal_tests;

use super::{model::*, storage};
use crate::{
    ingress::routing_store::{AdmittedPlan, StoredTarget},
    records::RecordClient,
    turns::execution_receipt::ExecutionVerifiers,
};
use cmaeg_core::seal::MasterKeyRing;
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct Journal {
    pub(crate) start_fence: Arc<super::observability_fence::StartFence>,
    pub(crate) external_outcomes: Option<Arc<crate::telemetry::external_outcome::Observer>>,
    pub(crate) accepted_answer_receipts: bool,
    pub(crate) whatsapp_flow_cards: Option<Arc<crate::interactions::InteractionStore>>,
    pub(super) start_measurement: Option<crate::telemetry::provider_start::Measurement>,
    pub(super) partitions: Option<crate::replicas::partition::Partitions>,
    pub(super) activity: Option<Arc<crate::activity::ActivityStore>>,
    pub(super) observer: Option<Arc<dyn crate::turns::observer::ActivityObserver>>,
    pub(super) execution_verifiers: Arc<ExecutionVerifiers>,
    pub(super) records: RecordClient,
    pub(super) keys: Arc<MasterKeyRing>,
    pub(crate) clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub(crate) clock_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub(super) busy_retry_max: std::time::Duration,
    pub(super) turn_timeout: std::time::Duration,
}
impl Journal {
    pub(super) fn observe_external(
        &self,
        scope: &crate::telemetry::external_outcome::Scope<'_>,
        observation: crate::telemetry::external_outcome::Observation,
        attempt: Option<crate::telemetry::external_outcome::Attempt>,
    ) {
        if let Some(observer) = &self.external_outcomes {
            observer.record(scope, (self.clock)(), observation, attempt);
        }
    }

    pub(super) fn receipts<'a>(
        &'a self,
        scope: &'a str,
        owner: &'a str,
        retained_until: i64,
    ) -> crate::delivery::retained_receipt::ReceiptStore<'a> {
        crate::delivery::retained_receipt::ReceiptStore {
            records: &self.records,
            keys: &self.keys,
            scope,
            owner,
            retained_until,
        }
    }

    pub fn new(records: RecordClient, keys: Arc<MasterKeyRing>) -> Self {
        Self {
            start_fence: Arc::new(super::observability_fence::StartFence::new(
                crate::TurnConfig::default().busy_retry_max
                    + crate::config::MediaConfig::default().prepare_budget
                    + std::time::Duration::from_secs(5),
            )),
            external_outcomes: None,
            accepted_answer_receipts: false,
            whatsapp_flow_cards: None,
            partitions: None,
            start_measurement: None,
            activity: None,
            observer: None,
            execution_verifiers: Arc::default(),
            busy_retry_max: crate::TurnConfig::default().busy_retry_max,
            turn_timeout: crate::TurnConfig::default().turn_timeout,
            clock_ms: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |value| value.as_millis().try_into().unwrap_or(i64::MAX))
            }),
            records: records.interactions(),
            keys,
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |value| value.as_secs().try_into().unwrap_or(i64::MAX))
            }),
        }
    }

    pub fn with_busy_retry_max(mut self, bound: std::time::Duration) -> Self {
        self.busy_retry_max = bound;
        self
    }

    pub fn with_turn_timeout(mut self, bound: std::time::Duration) -> Self {
        self.turn_timeout = bound;
        self
    }

    pub(crate) fn with_start_fence(mut self, bound: std::time::Duration) -> Self {
        self.start_fence = Arc::new(super::observability_fence::StartFence::new(bound));
        self
    }

    /// Share local admission order with dispatch when no replica queue owns ordering.
    pub fn order_admission(&self, plans: &mut crate::ingress::routing_store::PlanStore) {
        plans.start_fence = Some(self.start_fence.clone());
    }

    pub fn with_activity(mut self, activity: Arc<crate::activity::ActivityStore>) -> Self {
        self.activity = Some(activity);
        self
    }
    /// Attach lifecycle observation without replacing durable Activity storage.
    pub fn with_observer(
        mut self,
        observer: Arc<dyn crate::turns::observer::ActivityObserver>,
    ) -> Self {
        self.observer = Some(observer);
        self
    }
    pub(super) async fn observe(
        &self,
        identity: &crate::ingress::routing_store::EventIdentity,
        change: crate::activity::Change,
    ) {
        if let Some(observer) = &self.observer {
            observer
                .checkpoint(&identity.record_id, &identity.event_id, change.clone())
                .await;
        }
        if let Some(activity) = &self.activity {
            activity
                .observe(
                    identity.record_id.as_str(),
                    identity.event_id.as_str(),
                    &change,
                )
                .await;
        }
    }

    pub(super) fn renewal_due(&self, lease: &Lease) -> bool {
        if let Some(partition) = &lease.partition {
            return partition
                .deadline()
                .saturating_duration_since(tokio::time::Instant::now())
                <= crate::replicas::config::LEASE.saturating_sub(crate::replicas::config::RENEW);
        }
        self.partitions.is_some()
            || lease.state.ownership.until.saturating_sub((self.clock)()) <= 20
    }

    pub(super) async fn renew_if_needed(&self, lease: &mut Lease) -> Result<(), ExecutionError> {
        if self.renewal_due(lease) {
            self.renew(lease).await
        } else {
            self.guard(lease).await
        }
    }

    pub async fn renew(&self, lease: &mut Lease) -> Result<(), ExecutionError> {
        self.guard(lease).await?;
        let mut next = lease.state.clone();
        if let (Some(partitions), Some(token)) = (&self.partitions, &mut lease.partition) {
            partitions.renew(token).await?;
            next.ownership.until = token.until_seconds();
        } else {
            next.ownership.until = (self.clock)() + LEASE_SECONDS;
        }
        self.commit(lease, next).await
    }

    pub async fn release(&self, lease: &mut Lease) -> Result<(), ExecutionError> {
        self.guard(lease).await?;
        let mut next = lease.state.clone();
        next.ownership.until = (self.clock)();
        self.commit(lease, next).await?;
        if let (Some(partitions), Some(token)) = (&self.partitions, &lease.partition) {
            if lease.state.phase.terminal()
                || (lease.state.timed_out
                    && lease.state.timeout_settled
                    && !matches!(lease.state.phase, Phase::Starting | Phase::Unknown))
            {
                partitions.complete(token).await?;
            } else {
                partitions.release(token).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn transition(
        &self,
        lease: &mut Lease,
        phase: Phase,
    ) -> Result<(), ExecutionError> {
        self.guard(lease).await?;
        let mut next = lease.state.clone();
        next.phase = phase;
        self.commit(lease, next).await
    }

    pub(super) async fn commit(
        &self,
        lease: &mut Lease,
        mut next: TargetState,
    ) -> Result<(), ExecutionError> {
        let verified = self
            .write_state(&lease.partition, &mut next, Some(lease.state.version))
            .await?;
        lease.state = next;
        *lease.verified.lock().unwrap() = verified;
        Ok(())
    }

    /// Requires the exact numeric event's durable downstream receipt. Merely
    /// observing SSE or enqueueing a send cannot satisfy this checkpoint.
    /// Unknown effects block progress until explicitly reconciled.
    pub async fn acknowledge_delivery(
        &self,
        lease: &mut Lease,
        response_id: &str,
        cursor: u64,
    ) -> Result<(), ExecutionError> {
        let Phase::Accepted {
            response_id: expected,
            durable_cursor,
        } = &lease.state.phase
        else {
            return Err(ExecutionError::Invalid);
        };
        if expected != response_id
            || durable_cursor.is_some_and(|previous| cursor < previous)
            || !lease.state.delivery.as_ref().is_some_and(|checkpoint| {
                checkpoint.response_id == response_id
                    && checkpoint.cursor == cursor
                    && checkpoint.status.settled()
            })
        {
            return Err(ExecutionError::Invalid);
        }
        self.transition(
            lease,
            Phase::Accepted {
                response_id: response_id.into(),
                durable_cursor: Some(cursor),
            },
        )
        .await
    }
}

pub(super) fn validate(
    state: &TargetState,
    plan: &AdmittedPlan,
    target: &StoredTarget,
) -> Result<(), ExecutionError> {
    if state.kind != KIND
        || state.id != target.id
        || state.root != plan.admission_id
        || state.owner != plan.identity.owner
        || state.request_hash != plan.request_hash
        || state.retained_until != plan.retained_until
        || state.event_expires_at != target.launch.event.expires_at
        || (state.timeout_settled && !state.timed_out)
        || state.ownership.worker.is_empty()
        || state.ownership.worker.len() > 128
        || uuid::Uuid::parse_str(&state.ownership.claim).is_err()
        || (!matches!(state.phase, Phase::Pending | Phase::Refused { .. }) && state.body.is_none())
        || (matches!(state.phase, Phase::Pending) && state.body.is_some())
        || (plan.prepares_binding(target)
            && !matches!(state.phase, Phase::Pending | Phase::Refused { .. })
            && state.binding_preparation.is_none())
    {
        return Err(ExecutionError::Corrupt);
    }
    if let Some(checkpoint) = &state.delivery {
        let response = match &state.phase {
            Phase::Accepted { response_id, .. } | Phase::Completed { response_id, .. } => {
                response_id
            }
            _ => return Err(ExecutionError::Corrupt),
        };
        if &checkpoint.response_id != response
            || checkpoint
                .execution_attribution
                .as_ref()
                .is_some_and(|attribution| {
                    !checkpoint.terminal
                        || !checkpoint.status.settled()
                        || !attribution.matches(target.launch.provider.slug.as_str(), response)
                })
            || [&checkpoint.frame_hash, &checkpoint.effect_hash]
                .iter()
                .any(|hash| hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
            || storage::bytes(checkpoint)?.len() > 20 * 1024
            || matches!(checkpoint.status, super::DeliveryStatus::Settled { .. })
                && !checkpoint.status.settled()
            || matches!(&checkpoint.status, super::DeliveryStatus::Partial { receipt }
                if !receipt.has_parts() || !matches!(receipt.delivery,
                    crate::delivery::intents::DeliveryOutcome::Unknown { .. }))
        {
            return Err(ExecutionError::Corrupt);
        }
    }
    if let Some(preparation) = &state.binding_preparation {
        preparation.validate(plan, target)?;
        if !matches!(state.phase, Phase::Pending | Phase::Refused { .. })
            && preparation.resolved_generation().is_err()
        {
            return Err(ExecutionError::Corrupt);
        }
    }
    match &state.phase {
        Phase::Accepted { response_id, .. } | Phase::Completed { response_id, .. }
            if !valid_response(response_id) =>
        {
            Err(ExecutionError::Corrupt)
        }
        Phase::Refused { code } if code.is_empty() || code.len() > 128 => {
            Err(ExecutionError::Corrupt)
        }
        _ => Ok(()),
    }
}
pub(super) fn valid_response(id: &str) -> bool {
    !id.is_empty()
        && !matches!(id, "." | "..")
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}
