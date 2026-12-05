//! Per-target pool reconciler (`PoolOp 3`, `PoolOp 4`, `PoolOp 5`).
//!
//! Each owned, non-retired target advances by at most one fenced effect per
//! pass. Steady targets cost no write and no provider request: the decision
//! reads only the durable record and the provider's watch cache.
use std::sync::Arc;

use layer2_core::warm_pool::{
    validate_status_transition, LaneRelease, PoolOpKind, WarmPoolMode, WarmPoolStatus,
};
use layer3_adapter::agent_sandbox::PoolReconcileTrace;
use tokio::time::Instant;

use super::commit_events::{self, LeasedAttempt, ProviderAttempt, RecordAttempt};
use super::custody::Authority;
use super::failpoints;
use super::metrics;
use super::ports::{
    PoolControl, PoolControlError, PoolObservation, PoolReconcile, PoolRemoval, PoolStore,
    PoolTargetRecord, PoolTransition, PoolWake, WarmPoolV2Error,
};

/// What one target evaluation did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PoolStep {
    /// Durable target and provider observation agree; nothing was written.
    Steady,
    /// A fenced provider reconcile was applied and recorded.
    Converged,
    /// Another member holds an unexpired operation lease.
    Busy,
    /// A newer operation fence or retirement holds the target; nothing was written.
    Superseded,
    /// The provider refused or was unreachable; the failure was recorded.
    Failed(String),
    Activated,
    Draining,
    Removing,
    Retired,
    /// Draining waits for its cooldown to end at this time.
    WaitingUntil(i64),
    /// An idle on-demand cold pool asks to be revisited when its idle TTL ends.
    IdleUntil(i64),
    /// Draining waits for in-flight claims or a lane reference to clear.
    WaitingForClaims,
    /// Physical removal is still in progress at the provider.
    WaitingForProvider,
    /// A fenced status edge lost to a newer writer.
    Lost,
}

impl PoolStep {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Steady => "steady",
            Self::Converged => "converged",
            Self::Busy => "busy",
            Self::Superseded => "superseded",
            Self::Failed(_) => "failed",
            Self::Activated => "activated",
            Self::Draining => "draining",
            Self::Removing => "removing",
            Self::Retired => "retired",
            Self::WaitingUntil(_) => "waiting_cooldown",
            Self::IdleUntil(_) => "idle_ttl",
            Self::WaitingForClaims => "waiting_claims",
            Self::WaitingForProvider => "waiting_provider",
            Self::Lost => "lost",
        }
    }

    /// The time this target next needs attention without any other wakeup.
    pub(crate) fn retry_at_ms(&self) -> Option<i64> {
        match self {
            Self::WaitingUntil(at) | Self::IdleUntil(at) => Some(*at),
            _ => None,
        }
    }
}

enum Converge {
    Applied,
    Busy,
    Superseded,
    Failed(String),
}

impl From<Converge> for PoolStep {
    fn from(converge: Converge) -> Self {
        match converge {
            Converge::Applied => Self::Converged,
            Converge::Busy => Self::Busy,
            Converge::Superseded => Self::Superseded,
            Converge::Failed(reason) => Self::Failed(reason),
        }
    }
}

pub(crate) struct PoolTargetReconciler {
    store: Arc<dyn PoolStore>,
    control: Arc<dyn PoolControl>,
    wake: Arc<dyn PoolWake>,
}

impl PoolTargetReconciler {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        control: Arc<dyn PoolControl>,
        wake: Arc<dyn PoolWake>,
    ) -> Self {
        Self {
            store,
            control,
            wake,
        }
    }

    pub(crate) async fn reconcile(
        &self,
        record: &PoolTargetRecord,
        lanes: &[LaneRelease],
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let observation = self.control.observe(&record.target.pool_id);
        tracing::trace!(
            pool_id = %record.target.pool_id,
            provider_op_fence = ?observation.and_then(|observed| observed.op_fence),
            "evaluating warm pool v2 target"
        );
        metrics::record_target(record, observation, now_ms);
        let step = match record.target.status {
            WarmPoolStatus::Preparing => self.prepare(record, observation, member, now_ms).await,
            WarmPoolStatus::Active => self.serve(record, observation, member, now_ms).await,
            WarmPoolStatus::Draining => {
                self.drain(record, observation, lanes, member, now_ms).await
            }
            WarmPoolStatus::Removing => self.remove(record, member, now_ms).await,
            WarmPoolStatus::Retired => Ok(PoolStep::Steady),
        }?;
        metrics::controller_step("pool_target", step.label());
        Ok(step)
    }

    async fn prepare(
        &self,
        record: &PoolTargetRecord,
        observation: Option<PoolObservation>,
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let target = &record.target;
        if needs_converge(record, observation, target.target_replicas) {
            let kind = match target.mode {
                WarmPoolMode::LaneDefault => PoolOpKind::PrepareCandidate,
                WarmPoolMode::OperatorCustom => PoolOpKind::ResizePool,
                WarmPoolMode::OnDemandCold => PoolOpKind::EnsureColdPool,
            };
            return Ok(self
                .converge(record, false, kind, member, now_ms)
                .await?
                .into());
        }
        // A lane default stays prepared until its lane controller promotes it.
        let provisioned =
            observation.is_some_and(|observed| observed.observed && !observed.deleting);
        if target.mode == WarmPoolMode::LaneDefault || !provisioned {
            return Ok(PoolStep::Steady);
        }
        self.advance(
            record,
            WarmPoolStatus::Active,
            None,
            now_ms,
            PoolStep::Activated,
        )
        .await
    }

    async fn serve(
        &self,
        record: &PoolTargetRecord,
        observation: Option<PoolObservation>,
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let target = &record.target;
        if target.is_cold_idle_expired(now_ms) {
            return self
                .advance(
                    record,
                    WarmPoolStatus::Draining,
                    Some(now_ms),
                    now_ms,
                    PoolStep::Draining,
                )
                .await;
        }
        if needs_converge(record, observation, target.target_replicas) {
            if scale_to_zero_waits_for_claims(record, observation, target.target_replicas) {
                return Ok(PoolStep::WaitingForClaims);
            }
            let converged = self
                .converge(record, false, PoolOpKind::ResizePool, member, now_ms)
                .await?;
            return Ok(converged.into());
        }
        // PoolOp 3: revisit exactly when the idle TTL ends, not at the next safety sweep.
        // An expired pool returned above, so the deadline is always in the future here.
        Ok(target
            .cold_idle_deadline_ms()
            .map_or(PoolStep::Steady, PoolStep::IdleUntil))
    }

    async fn drain(
        &self,
        record: &PoolTargetRecord,
        observation: Option<PoolObservation>,
        lanes: &[LaneRelease],
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let target = &record.target;
        // Stop spare creation first. A pool whose resources never existed is not created.
        if observation.is_some_and(|observed| observed.desired_replicas > 0) {
            if scale_to_zero_waits_for_claims(record, observation, 0) {
                return Ok(PoolStep::WaitingForClaims);
            }
            let converged = self
                .converge(record, true, PoolOpKind::DrainPool, member, now_ms)
                .await?;
            return Ok(converged.into());
        }
        let referenced = lanes
            .iter()
            .any(|lane| lane.is_pool_referenced(&target.pool_id));
        if target.active_claims != 0 || referenced {
            return Ok(PoolStep::WaitingForClaims);
        }
        // Without a recorded cooldown the drain was immediate (cold expiry or abort).
        let eligible_at = target.retire_eligible_after_ms.unwrap_or(now_ms);
        if now_ms < eligible_at {
            return Ok(PoolStep::WaitingUntil(eligible_at));
        }
        if validate_status_transition(
            target.status,
            WarmPoolStatus::Removing,
            target.active_claims,
        )
        .is_err()
        {
            return Ok(PoolStep::WaitingForClaims);
        }
        self.advance(
            record,
            WarmPoolStatus::Removing,
            None,
            now_ms,
            PoolStep::Removing,
        )
        .await
    }

    async fn remove(
        &self,
        record: &PoolTargetRecord,
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let pool_id = &record.target.pool_id;
        let Some(held) = self
            .store
            .take_pool_op(pool_id, PoolOpKind::RetirePool, member, now_ms)
            .await?
        else {
            return Ok(PoolStep::Busy);
        };
        let Some(lease) = held.target.op_lease.clone() else {
            return Ok(PoolStep::Busy);
        };
        let binding = held.binding.as_ref();
        let removal = self
            .control
            .retire(
                pool_id,
                binding.map(|binding| binding.uid.as_str()),
                binding.map(|binding| binding.template_uid.as_str()),
            )
            .await;
        match removal {
            Ok(PoolRemoval::Removed) => {
                let retired = self
                    .store
                    .transition_pool(&PoolTransition {
                        pool_id,
                        from: WarmPoolStatus::Removing,
                        to: WarmPoolStatus::Retired,
                        expected_op_fence: Some(lease.op_fence),
                        retire_eligible_after_ms: None,
                        now_ms,
                    })
                    .await?;
                if !retired {
                    return Ok(PoolStep::Lost);
                }
                commit_events::pool_transition_committed(
                    &held,
                    WarmPoolStatus::Removing,
                    WarmPoolStatus::Retired,
                    Some((lease.op_id.as_str(), lease.op_fence)),
                );
                Ok(PoolStep::Retired)
            }
            Ok(PoolRemoval::PendingPoolDeletion | PoolRemoval::PendingTemplateDeletion) => {
                Ok(PoolStep::WaitingForProvider)
            }
            Err(PoolControlError::Superseded) => Ok(PoolStep::Superseded),
            Err(PoolControlError::Unavailable(reason)) => {
                let recorded = self
                    .store
                    .record_reconcile(pool_id, &lease, None, Some(&reason), now_ms)
                    .await?;
                Ok(if recorded {
                    PoolStep::Failed(reason)
                } else {
                    PoolStep::Superseded
                })
            }
        }
    }

    /// Hold the pool's operation lease and apply its replica target at the provider.
    async fn converge(
        &self,
        record: &PoolTargetRecord,
        to_zero: bool,
        kind: PoolOpKind,
        member: &str,
        now_ms: i64,
    ) -> Result<Converge, WarmPoolV2Error> {
        // The lease runs from `now_ms`; time spent from here counts against it.
        let started = Instant::now();
        let pool_id = &record.target.pool_id;
        let Some(held) = self
            .store
            .take_pool_op(pool_id, kind, member, now_ms)
            .await?
        else {
            return Ok(Converge::Busy);
        };
        let Some(lease) = held.target.op_lease.clone() else {
            return Ok(Converge::Busy);
        };
        let request = PoolReconcile {
            pool_id: pool_id.clone(),
            configuration: held.configuration.clone(),
            target_replicas: if to_zero {
                0
            } else {
                held.target.target_replicas
            },
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            release_seq: held.target.release_seq,
        };
        // FP5: a qualification build may hold the leased write here.
        let hold_id = failpoints::before_provider_write(&held, &lease).await;
        let attempt = LeasedAttempt {
            pool_id,
            op_id: &lease.op_id,
            op_fence: lease.op_fence,
            hold_id,
        };
        // Before any provider mutation, creation of an absent pool included,
        // the durable target must still name this lease. A refusal is read-only.
        let elapsed = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let pass_now = now_ms.saturating_add(elapsed);
        let authority = Authority::read(&*self.store, pool_id, &lease, pass_now).await;
        let mut trace = PoolReconcileTrace::default();
        if authority.refusal.is_some() {
            let unattempted = ProviderAttempt::NotAttempted;
            attempt.completed(unattempted, &trace, RecordAttempt::Unexecuted, &authority);
            return authority.error.map_or(Ok(Converge::Superseded), Err);
        }
        let (binding, failure) = match self.control.reconcile(&request, &mut trace).await {
            Ok(binding) => (Some(binding), None),
            Err(PoolControlError::Superseded) => {
                // Read-only: the refused attempt writes nothing durable.
                let refused = ProviderAttempt::Superseded;
                attempt.completed(refused, &trace, RecordAttempt::Unexecuted, &authority);
                attempt.observe_durable_target(&*self.store).await;
                return Ok(Converge::Superseded);
            }
            Err(PoolControlError::Unavailable(reason)) => (None, Some(reason)),
        };
        let recorded = self
            .store
            .record_reconcile(
                pool_id,
                &lease,
                binding.as_ref(),
                failure.as_deref(),
                now_ms,
            )
            .await?;
        let provider = if failure.is_some() {
            ProviderAttempt::Unavailable
        } else {
            ProviderAttempt::Applied
        };
        let record = if recorded {
            RecordAttempt::Recorded
        } else {
            RecordAttempt::StaleFence
        };
        attempt.completed(provider, &trace, record, &authority);
        Ok(match (recorded, failure) {
            (false, _) => Converge::Superseded,
            (true, None) => Converge::Applied,
            (true, Some(reason)) => Converge::Failed(reason),
        })
    }

    /// Apply one unleased status edge and wake the pool's owner on success.
    async fn advance(
        &self,
        record: &PoolTargetRecord,
        to: WarmPoolStatus,
        retire_eligible_after_ms: Option<i64>,
        now_ms: i64,
        step: PoolStep,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let target = &record.target;
        let applied = self
            .store
            .transition_pool(&PoolTransition {
                pool_id: &target.pool_id,
                from: target.status,
                to,
                expected_op_fence: target.op_lease.as_ref().map(|lease| lease.op_fence),
                retire_eligible_after_ms,
                now_ms,
            })
            .await?;
        if !applied {
            return Ok(PoolStep::Lost);
        }
        commit_events::pool_transition_committed(
            record,
            target.status,
            to,
            target
                .op_lease
                .as_ref()
                .map(|lease| (lease.op_id.as_str(), lease.op_fence)),
        );
        self.wake.pool_committed(&target.pool_id);
        Ok(step)
    }
}

/// §6.1: `replicas = 0` reaches the provider only after every in-flight claim settled,
/// so a member committed by Txn-1 but not yet adopted is never scaled away. Creating a
/// pool that has no provider replicas yet is never held back.
pub(crate) fn scale_to_zero_waits_for_claims(
    record: &PoolTargetRecord,
    observation: Option<PoolObservation>,
    replicas: u32,
) -> bool {
    replicas == 0
        && record.target.active_claims != 0
        && observation.is_some_and(|observed| observed.desired_replicas > 0)
}

/// True when the provider may differ from the durable target or an operation is pending.
pub(crate) fn needs_converge(
    record: &PoolTargetRecord,
    observation: Option<PoolObservation>,
    target_replicas: u32,
) -> bool {
    record.target.op_lease.is_some()
        || record.binding.is_none()
        || observation.is_none_or(|observed| {
            !observed.observed || observed.desired_replicas != target_replicas
        })
}
