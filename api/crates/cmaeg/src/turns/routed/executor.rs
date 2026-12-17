//! Fenced scheduler execution. Accepted responses replay through GET only.
use super::{
    replay_projection::ReplayProjection,
    retained_recovery::RetainedRecovery,
    scheduler::{Disposition, TargetExecutor, WorkItem},
    DispatchOutcome, ExecutionError, FrameDelivery, FrozenTurn, HttpExecutionPort, Journal, Lease,
    ReattachError, RoutedDelivery, ToolReplyStatus,
};
use crate::telemetry::routed_turn;
use crate::{
    telemetry::turn_trace::{BoundOperation, Outcome, Stage},
    turns::tracker::TurnTracker,
    DeliveryConfig,
};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;
#[path = "executor_batch.rs"]
mod batch;
#[path = "executor_replay.rs"]
mod replay;
#[path = "executor_tools.rs"]
mod tools;

const RETRY: Duration = Duration::from_secs(5);
const RENEW: Duration = Duration::from_secs(10);
const GET_BOUND: Duration = Duration::from_secs(15);
const INVOCATION_BOUND: Duration = Duration::from_secs(60);
const MAX_FRAMES: usize = 4096;
const MAX_RECONNECTS: usize = 3;

pub struct RoutedTargetExecutor {
    port: Arc<HttpExecutionPort>,
    delivery: RoutedDelivery,
    tracker: Arc<TurnTracker>,
    worker: String,
    failure_text: String,
    acknowledgement_text: String,
    preparation_acknowledgement: bool,
    retained_recovery: Option<RetainedRecovery>,
    pub(crate) frame_limit: usize,
    pub(super) renew_interval: Duration,
    pub(super) invocation_bound: Duration,
}
impl RoutedTargetExecutor {
    pub fn new(
        port: Arc<HttpExecutionPort>,
        delivery: RoutedDelivery,
        tracker: Arc<TurnTracker>,
        config: &DeliveryConfig,
    ) -> Self {
        let renew_interval = if port.clone().dispatcher().journal().partitions.is_some() {
            crate::replicas::config::RENEW
        } else {
            RENEW
        };
        Self {
            port,
            delivery,
            tracker,
            worker: format!("routed-{}", uuid::Uuid::new_v4()),
            failure_text: config.failure_text.clone(),
            acknowledgement_text: config.ack_text.clone(),
            preparation_acknowledgement: false,
            retained_recovery: None,
            frame_limit: MAX_FRAMES,
            renew_interval,
            invocation_bound: INVOCATION_BOUND,
        }
    }
    pub(crate) fn with_legacy_recovery_pacing(mut self) -> Self {
        self.retained_recovery = Some(RetainedRecovery::new());
        self
    }

    pub(crate) fn with_preparation_acknowledgement(mut self, enabled: bool) -> Self {
        self.preparation_acknowledgement = enabled;
        self
    }

    async fn run(&self, work: &WorkItem) -> Result<Disposition, ExecutionError> {
        let recovery = self.retained_recovery.as_ref();
        if recovery.is_some_and(|recovery| recovery.is_deferred(&work.target_id)) {
            return Ok(Disposition::Settled);
        }
        let dispatcher = self
            .port
            .clone()
            .dispatcher()
            .with_readiness_acknowledgement(
                self.delivery.coordinator.clone(),
                &self.acknowledgement_text,
                self.preparation_acknowledgement,
            )
            .with_failure_text(&self.failure_text);
        let journal = dispatcher.journal();
        let outcome = dispatcher
            .dispatch_with_recovery(
                &work.identity,
                &work.target_id,
                &self.worker,
                recovery,
                work.admitted.as_ref(),
            )
            .await?;
        let DispatchOutcome::Replay {
            mut lease,
            body,
            plan,
            ..
        } = outcome
        else {
            return Ok(match outcome {
                DispatchOutcome::Retry(delay) => Disposition::Retry(delay),
                DispatchOutcome::Terminal(phase) => {
                    if let super::Phase::Refused { ref code } = phase {
                        if code == super::expiry::EXPIRED_BEFORE_START {
                            self.delivery
                                .report_expired_before_start(&work.identity, &work.target_id)
                                .await?;
                        } else if recovery.is_none() {
                            self.delivery
                                .report_refused(&work.identity, &work.target_id, code)
                                .await?;
                        }
                    }
                    if let Some(recovery) = recovery {
                        recovery.defer(&work.target_id);
                    }
                    Disposition::Settled
                }
                _ => Disposition::Settled,
            });
        };
        let context = self
            .delivery
            .capture_replay_plan(plan, &lease, *body)
            .await?;
        let deadline = journal.execution_deadline(&lease)?;
        let mut released = false;
        let mut association = None;
        let result = match tokio::time::timeout_at(
            deadline,
            self.replay(
                work,
                &dispatcher,
                &mut lease,
                &context,
                &mut released,
                &mut association,
            ),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                replay::persist_association(&mut association, journal, &mut lease).await?;
                if released {
                    Ok(Disposition::Settled)
                } else {
                    dispatcher
                        .timeout_replay(&work.identity, &work.target_id, &mut lease)
                        .await
                        .map(|_| Disposition::Settled)
                }
            }
        };
        let result = result.map(|outcome| match outcome {
            Disposition::Retry(delay) => {
                Disposition::Retry(delay.min(deadline.saturating_duration_since(Instant::now())))
            }
            other => other,
        });
        if let Some(recovery) = recovery {
            if matches!(
                result,
                Err(ExecutionError::AuthorityChanged | ExecutionError::Expired)
            ) && lease.state.event_expires_at <= (journal.clock)()
            {
                recovery.defer(&work.target_id);
            }
        }
        // A failed release leaves the bounded lease as the recovery authority.
        // In particular, never attempt to overwrite a newer owner's record.
        if journal.partitions.is_some() {
            let pending = self
                .delivery
                .retained_reply_observation(&work.identity, &work.target_id, None)
                .await;
            if matches!(pending, Ok((ToolReplyStatus::Pending, Some(_)))) {
                let _ = self.wait_for_tool(work, journal, &mut lease).await;
            }
            // A replay error (or failed observation) cannot revoke another
            // live scope. Only proved absence of Pending authorizes release.
            if matches!(
                self.delivery
                    .retained_reply_observation(&work.identity, &work.target_id, None)
                    .await,
                Ok((_, None))
            ) {
                let _ = journal.release(&mut lease).await;
            }
        } else if !released {
            let _ = journal.release(&mut lease).await;
        }
        result
    }
}
impl TargetExecutor for RoutedTargetExecutor {
    fn execute<'a>(&'a self, work: &'a WorkItem) -> BoxFuture<'a, Disposition> {
        Box::pin(routed_turn::observe_execution(async move {
            match Box::pin(self.run(work)).await {
                Ok(result) => result,
                Err(error) => {
                    tracing::warn!(target_sha256 = %super::storage::hash(work.target_id.as_bytes()), ?error, "routed execution deferred");
                    match error {
                        ExecutionError::Busy
                        | ExecutionError::LostLease
                        | ExecutionError::Unavailable
                        | ExecutionError::Uncertain => Disposition::Retry(RETRY),
                        _ => Disposition::Settled,
                    }
                }
            }
        }))
    }
}

fn progress_due(journal: &Journal, lease: &Lease, body: &FrozenTurn) -> Option<Instant> {
    let delay = body.delivery.policy.ack_after_ms;
    if delay == 0 || !body.delivery.destination.is_origin() {
        return None;
    }
    let now = (journal.clock_ms)();
    let accepted = lease.state.accepted_at_ms.unwrap_or(now);
    let remaining = accepted
        .saturating_add(i64::from(delay))
        .saturating_sub(now)
        .max(0);
    Some(Instant::now() + Duration::from_millis(remaining as u64))
}
