//! Timeout fencing shared by Sandbox, Workspace, and Agent operations.

use std::{error::Error, future::Future, time::Duration};

use super::context::{derive_supervisor_key, projected_provider_object};
use super::driver_rules::{
    fenced_rollback_plan, optional_timeout_refresh, retry_metric_class, retry_publication,
    retry_wake_plan, rollback_key_request, rollback_observation_matches, rollback_publication_plan,
    timeout_delay_ms, timeout_entry, timeout_timer, typed_timeout_refresh, RetryPublication,
    RollbackObservation, TimeoutCustodyRefresh, TimeoutEntry,
};
use super::timeout_observation_rules::{timed_effect, TimedEffect};
use super::{
    phase_b_action, retry_timestamp, rollback_authority_matches, rollback_cause_applies,
    rollback_target_is_quiescent, wall_budget_open, PhaseBAction, RollbackAllocation,
    RollbackAuthority, RollbackCauseKind, RollbackFinality, RollbackReceiver,
};
use super::{OperationContext, QuiescenceTarget};
use cma_sandbox_domain::lease::MajorOpKind;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("driver_spec.rs");

/// Identity confirmed by the effect receipt and bound to its observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone)]
pub struct QuiescenceAuthority {
    /// Action ID echoed by the authenticated receipt.
    pub action_key: String,
    pub runtime_generation: u64,
    pub owner_member: String,
    pub owner_epoch: u64,
}

/// Facts observed after the external fence took effect on the recorded target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "kind", rename_all = "snake_case"))]
#[derive(Debug, Clone)]
pub enum QuiescenceEvidence {
    Allocation {
        authority: QuiescenceAuthority,
        target: QuiescenceTarget,
        late_requests_fenced: bool,
        inventory_complete: bool,
        surviving_pods: usize,
    },
    AgentSlot {
        authority: QuiescenceAuthority,
        runtime_id: String,
        boot_id: String,
        slot: String,
        authority_fence: u64,
        surviving_processes: usize,
    },
    RetainedRuntime {
        authority: QuiescenceAuthority,
        runtime_id: String,
        boot_id: String,
        home_identity: String,
        suspend_dispatch_closed: bool,
        original_runtime_ready: bool,
    },
}

#[derive(Debug, Clone)]
pub struct QuiescenceProof(QuiescenceEvidence);

pub trait RollbackConfirmation {
    fn observation(&self) -> RollbackObservation<'_>;

    // formal: core — Select rollback_key_request for the typed proof, apply derive_supervisor_key at the tested digest boundary, and match the complete supplied-key observation. | fenced_timeout::driver_rules::rollback_observation_matches
    fn matches(&self, context: &OperationContext) -> bool {
        rollback_confirmation_matches(context, self.observation())
    }
}

impl RollbackConfirmation for QuiescenceProof {
    // formal: no decision — Borrow the exact proof evidence.
    fn observation(&self) -> RollbackObservation<'_> {
        RollbackObservation::Quiescence(QuiescenceProof::observation(self))
    }
}

impl<T> RollbackConfirmation for (QuiescenceProof, T) {
    // formal: no decision — Borrow the exact proof evidence from the first field; the paired receipt is separate.
    fn observation(&self) -> RollbackObservation<'_> {
        RollbackObservation::Quiescence(self.0.observation())
    }
}

// formal: core — Use rollback_key_request and the tested derive_supervisor_key digest boundary before evaluating the complete supplied-key observation. | fenced_timeout::driver_rules::rollback_observation_matches
fn rollback_confirmation_matches(
    context: &OperationContext,
    observation: RollbackObservation<'_>,
) -> bool {
    let key = rollback_key_request(context, observation).map(derive_supervisor_key);
    rollback_observation_matches(context, key.as_ref().map(|key| key.as_str()), observation)
}

impl QuiescenceProof {
    // formal: core — Retain the exact evidence after rollback_key_request, the tested derive_supervisor_key digest boundary and the complete supplied-key quiescence decision. | fenced_timeout::driver_rules::quiescence_proof_matches
    pub fn confirm(ctx: &OperationContext, evidence: QuiescenceEvidence) -> Option<Self> {
        let proof = Self(evidence);
        proof.matches(ctx).then_some(proof)
    }

    // formal: no decision — Borrow the recorded evidence.
    pub fn observation(&self) -> &QuiescenceEvidence {
        &self.0
    }

    // formal: core — Use rollback_key_request to select the original context identity, derive_supervisor_key at the tested opaque digest boundary, and quiescence_proof_matches for the whole supplied-key authority and finality decision. | fenced_timeout::driver_rules::quiescence_proof_matches
    pub fn matches(&self, ctx: &OperationContext) -> bool {
        rollback_confirmation_matches(ctx, RollbackObservation::Quiescence(self.observation()))
    }
}

/// Check that the exact observed owner, action, target and physical finality authorize rollback publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiescence_evidence_result(ctx, expected_key, evidence, result)))]
pub fn quiescence_evidence_matches(
    ctx: &OperationContext,
    expected_key: &str,
    evidence: &QuiescenceEvidence,
) -> bool {
    let lease = ctx.lease.observe();
    let observed = match evidence {
        QuiescenceEvidence::Allocation { authority, .. }
        | QuiescenceEvidence::AgentSlot { authority, .. }
        | QuiescenceEvidence::RetainedRuntime { authority, .. } => authority,
    };
    if !rollback_authority_matches(
        lease.phase,
        Some(RollbackAuthority {
            action_key: expected_key,
            runtime_generation: ctx.runtime_generation,
            owner_member: lease.owner,
            owner_epoch: ctx.owner_epoch,
        }),
        RollbackAuthority {
            action_key: observed.action_key.as_str(),
            runtime_generation: observed.runtime_generation,
            owner_member: observed.owner_member.as_str(),
            owner_epoch: observed.owner_epoch,
        },
    ) {
        return false;
    }
    let facts = match (&ctx.quiescence_target, evidence) {
        (
            QuiescenceTarget::Allocation {
                allocation_id,
                claim,
                controller,
            },
            QuiescenceEvidence::Allocation {
                target:
                    QuiescenceTarget::Allocation {
                        allocation_id: observed_id,
                        claim: observed_claim,
                        controller: observed_controller,
                    },
                late_requests_fenced,
                inventory_complete,
                surviving_pods,
                ..
            },
        ) => RollbackFinality::Allocation {
            expected: RollbackAllocation {
                allocation_id: allocation_id.as_str(),
                claim: projected_provider_object(claim),
                controller: projected_provider_object(controller),
            },
            observed: RollbackAllocation {
                allocation_id: observed_id.as_str(),
                claim: projected_provider_object(observed_claim),
                controller: projected_provider_object(observed_controller),
            },
            late_requests_fenced: *late_requests_fenced,
            inventory_complete: *inventory_complete,
            surviving_pods: *surviving_pods,
        },
        (
            QuiescenceTarget::AgentSlot {
                runtime_id: expected_runtime,
                boot_id: expected_boot,
                slot: expected_slot,
                authority_fence: old_fence,
            },
            QuiescenceEvidence::AgentSlot {
                runtime_id,
                boot_id,
                slot,
                authority_fence,
                surviving_processes,
                ..
            },
        ) => RollbackFinality::AgentSlot {
            expected: RollbackReceiver {
                runtime_id: expected_runtime.as_str(),
                boot_id: expected_boot.as_str(),
                scope_id: expected_slot.as_str(),
            },
            observed: RollbackReceiver {
                runtime_id: runtime_id.as_str(),
                boot_id: boot_id.as_str(),
                scope_id: slot.as_str(),
            },
            old_fence: *old_fence,
            new_fence: *authority_fence,
            surviving_processes: *surviving_processes,
        },
        (
            QuiescenceTarget::RetainedRuntime {
                runtime_id: expected_runtime,
                boot_id: expected_boot,
                home_identity: expected_home,
            },
            QuiescenceEvidence::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
                suspend_dispatch_closed,
                original_runtime_ready,
                ..
            },
        ) => RollbackFinality::RetainedRuntime {
            expected: RollbackReceiver {
                runtime_id: expected_runtime.as_str(),
                boot_id: expected_boot.as_str(),
                scope_id: expected_home.as_str(),
            },
            observed: RollbackReceiver {
                runtime_id: runtime_id.as_str(),
                boot_id: boot_id.as_str(),
                scope_id: home_identity.as_str(),
            },
            resource: ctx.rollback_resource(),
            operation: lease.kind,
            suspend_dispatch_closed: *suspend_dispatch_closed,
            original_runtime_ready: *original_runtime_ready,
        },
        _ => return false,
    };
    rollback_target_is_quiescent(facts)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackCause {
    Deadline,
    EffectRefused,
    CreateCredentialExpiry,
}

impl RollbackCause {
    /// Credential expiry rolls back only Sandbox creation. Other causes use the current operation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_cause_scope(self, ctx, result)))]
    pub fn applies_to(self, ctx: &OperationContext) -> bool {
        let cause = match self {
            Self::Deadline => RollbackCauseKind::Deadline,
            Self::EffectRefused => RollbackCauseKind::EffectRefused,
            Self::CreateCredentialExpiry => RollbackCauseKind::CreateCredentialExpiry,
        };
        rollback_cause_applies(cause, ctx.rollback_resource(), ctx.lease.observe().kind)
    }
}

// Rule — Only a Pause with an applicable cause and exact quiescence evidence may publish cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures pause_cancellation_authority_result(ctx, cause, key, evidence, accepted)))]
pub fn pause_cancellation_authorized(
    ctx: &OperationContext,
    cause: RollbackCause,
    key: &str,
    evidence: &QuiescenceEvidence,
) -> bool {
    matches!(ctx.lease.observe().kind, MajorOpKind::PauseSandbox)
        && cause.applies_to(ctx)
        && quiescence_evidence_matches(ctx, key, evidence)
}

/// Rule — Only a durable rollback fence authorizes finality checks. Keep the cause returned by that fence, including on replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_fence_cause_result(observed, result)))]
pub fn rollback_fence_cause(observed: Confirmed<RollbackCause>) -> Result<RollbackCause, Outcome> {
    match observed {
        Confirmed::Applied(cause) | Confirmed::Replayed(cause) => Ok(cause),
        Confirmed::StaleFence => Err(Outcome::StaleFence),
        Confirmed::Superseded => Err(Outcome::Superseded),
    }
}

/// Rule — Advance with the exact refreshed custody or report that the attempt was superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refreshed_timeout_custody_result(observed, result)))]
pub fn refreshed_timeout_custody<C>(observed: Option<C>) -> Result<C, Outcome> {
    match observed {
        Some(current) => Ok(current),
        None => Err(Outcome::Superseded),
    }
}

/// Rule — Forward the exact observed finality proof for a custody reread. An absent proof keeps rollback pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_finality_read_result(observed, result)))]
pub fn rollback_finality_read<P>(observed: Option<P>) -> Result<P, Outcome> {
    match observed {
        Some(proof) => Ok(proof),
        None => Err(Outcome::AwaitingQuiescence),
    }
}

type PhaseBError = super::PhaseBError<Duration, Instant>;

/// A transaction result after commit or authoritative readback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmed<T> {
    Applied(T),
    Replayed(T),
    StaleFence,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Published,
    RolledBack,
    RetryScheduled,
    AwaitingQuiescence,
    StaleFence,
    Superseded,
}

impl Confirmed<()> {
    /// Only a confirmed durable retry may emit its observation and arm a wake.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_is_confirmed(self, result)))]
    pub fn confirms_retry(self) -> bool {
        matches!(self, Self::Applied(()) | Self::Replayed(()))
    }

    /// Preserve the intended success on either form of commit confirmation, or retain the exact refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_outcome(self, success, result)))]
    pub fn resolve(self, success: Outcome) -> Outcome {
        match self {
            Self::Applied(()) | Self::Replayed(()) => success,
            Self::StaleFence => Outcome::StaleFence,
            Self::Superseded => Outcome::Superseded,
        }
    }
}

/// Express the delay until the committed retry time within the signed millisecond range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_wake_result(ready_at, now, result)))]
pub fn retry_wake_ms(ready_at: i64, now: i64) -> u64 {
    let remaining = super::saturate_timestamp(i128::from(ready_at) - i128::from(now));
    if remaining > 0 {
        remaining as u64
    } else {
        0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError<E> {
    #[error(transparent)]
    Store(#[from] E),
    #[error("rollback evidence does not match the admitted operation")]
    MismatchedProof,
    #[error("admitted deadline is outside the clock's range")]
    InvalidDeadline,
}

/// Map the one typed runtime failure to the owning store's existing error.
pub trait TimeoutError: Error + Send + Sync + 'static {
    fn retained_runtime_unverified() -> Self;
}

#[async_trait::async_trait]
pub trait TimeoutPersistence: Send + Sync {
    type Error: TimeoutError;

    /// Return the context for the next guarded step, or None when custody is gone.
    /// The guarded write must check custody again. A returned context alone does
    /// not prove a fresh read.
    async fn refresh_incarnation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<OperationContext>, Self::Error>;

    /// Read the next custody observation. The default adapts the original optional
    /// port. A store that distinguishes a higher write fence can return it directly.
    // formal: blocked — Await the original optional custody port and apply optional_timeout_refresh to preserve its exact result and error. | fenced_timeout::driver::rollback_driver_stops_before_publication_without_current_proof
    async fn refresh_timeout_custody(
        &self,
        ctx: &OperationContext,
    ) -> Result<TimeoutCustodyRefresh, Self::Error> {
        self.refresh_incarnation(ctx)
            .await
            .map(optional_timeout_refresh)
    }

    /// Install R1 and keep its original cause. None requests a confirmed R1
    /// read for recovery after restart.
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, Self::Error>;

    async fn schedule_retry(
        &self,
        ctx: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, Self::Error>;

    /// Arm a local delayed wake hint after `schedule_retry` commits.
    // formal: no decision — An adapter without a local wake does nothing.
    fn arm_retry_wake(&self, _wake_at: Instant, _ready_at_ms: i64) {}
}

/// Headroom reserved inside RestartAgent's hard deadline for inline rollback.
pub const RESTART_AGENT_ROLLBACK_HEADROOM_MS: i64 = 4_000;

pub struct FencedTimeoutGuard<'a, E> {
    persistence: &'a dyn TimeoutPersistence<Error = E>,
    now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
}

impl<'a, E: TimeoutError> FencedTimeoutGuard<'a, E> {
    // formal: no decision — Store the supplied persistence port and clock.
    pub fn new(
        persistence: &'a dyn TimeoutPersistence<Error = E>,
        now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
    ) -> Self {
        Self {
            persistence,
            now_ms,
        }
    }

    /// C checks Executing in its guarded transaction. R checks FencingRollback
    /// and the proof under current custody in its guarded transaction.
    // formal: blocked — Apply the selected deadline, fence, finality and publication steps in their proved order. | Tokio timer and async ports | The proved rules select each step, including distinct higher-fence and missing custody outcomes before guarded work. This function awaits the attempt, the store and the provider between them. | rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication
    pub async fn run<T, R: RollbackConfirmation>(
        &self,
        ctx: &OperationContext,
        phase_b: impl Future<Output = Result<T, PhaseBError>>,
        fence_and_confirm: impl AsyncFnOnce(&OperationContext) -> Result<Option<R>, ExecError<E>>,
        commit_c: impl AsyncFnOnce(T) -> Result<Confirmed<()>, E>,
        commit_r: impl AsyncFnOnce(R, RollbackCause) -> Result<Confirmed<()>, E>,
    ) -> Result<Outcome, ExecError<E>> {
        let cause = 'rollback: {
            let mut now_ms = None;
            let (deadline, remaining_ms) = loop {
                match timeout_entry(
                    ctx.lease.phase,
                    ctx.lease.op_kind,
                    ctx.lease.deadline_at_ms,
                    now_ms,
                ) {
                    TimeoutEntry::BeginRollback(cause) => break 'rollback cause,
                    TimeoutEntry::ReadWall => now_ms = Some((self.now_ms)()),
                    TimeoutEntry::Poll {
                        deadline_ms,
                        remaining_ms,
                    } => break (deadline_ms, remaining_ms),
                }
            };
            let expires =
                timeout_timer(Instant::now().checked_add(Duration::from_millis(remaining_ms)))
                    .map_err(|_| ExecError::InvalidDeadline)?;
            let effect = tokio::time::timeout_at(expires, phase_b).await;
            let now = (self.now_ms)();
            let observed = match timed_effect(effect, now, deadline) {
                TimedEffect::Observed(reply) => Some(reply),
                TimedEffect::Deadline => None,
                TimedEffect::LookAgain => return Ok(Outcome::AwaitingQuiescence),
            };
            let local_remaining_ns = wall_budget_open(now, deadline)
                .then(|| expires.saturating_duration_since(Instant::now()).as_nanos());
            let ms = |duration: Duration| timeout_delay_ms(duration.as_millis());
            let (ready_at, class) =
                match phase_b_action(observed, now, deadline, local_remaining_ns) {
                    PhaseBAction::Superseded => return Ok(Outcome::Superseded),
                    PhaseBAction::Publish(output) => {
                        return Ok(constructed(|| commit_c(output))
                            .await?
                            .resolve(Outcome::Published));
                    }
                    PhaseBAction::RetainedRuntimeUnverified => {
                        return Err(E::retained_runtime_unverified().into());
                    }
                    PhaseBAction::CreateCredentialExpiry => {
                        break 'rollback Some(RollbackCause::CreateCredentialExpiry);
                    }
                    PhaseBAction::EffectRefused => {
                        break 'rollback Some(RollbackCause::EffectRefused)
                    }
                    PhaseBAction::Deadline => break 'rollback Some(RollbackCause::Deadline),
                    PhaseBAction::RetryAfter(delay) => {
                        (retry_timestamp(now, ms(delay), 0, deadline), None)
                    }
                    PhaseBAction::RetryNativeHomeAt { ready_at, class } => {
                        let obs = Instant::now();
                        let at = retry_timestamp(
                            now,
                            ms(ready_at.saturating_duration_since(obs)),
                            ms(obs.saturating_duration_since(ready_at)),
                            deadline,
                        );
                        (at, class)
                    }
                };
            let observed = self.persistence.refresh_timeout_custody(ctx).await?;
            let current = match typed_timeout_refresh(observed) {
                Ok(current) => current,
                Err(outcome) => return Ok(outcome),
            };
            let scheduled = self.persistence.schedule_retry(&current, ready_at).await?;
            match retry_publication(scheduled, class) {
                RetryPublication::Refused(outcome) => return Ok(outcome),
                RetryPublication::Confirmed { class, outcome } => {
                    native_retry_published(class);
                    let wait = Duration::from_millis(retry_wake_ms(ready_at, (self.now_ms)()));
                    if let Some((wake, ready_at)) =
                        retry_wake_plan(Instant::now().checked_add(wait), ready_at)
                    {
                        self.persistence.arm_retry_wake(wake, ready_at);
                    }
                    return Ok(outcome);
                }
            }
        };
        let observed = self.persistence.refresh_timeout_custody(ctx).await?;
        let current = match typed_timeout_refresh(observed) {
            Ok(current) => current,
            Err(outcome) => return Ok(outcome),
        };
        let fence = self
            .persistence
            .mark_fencing_rollback(&current, cause)
            .await?;
        let (mut rollback, phase, cause) = match fenced_rollback_plan(fence, current) {
            Ok(plan) => plan,
            Err(outcome) => return Ok(outcome),
        };
        rollback.lease.phase = phase;
        let action = rollback.quiescence_key();
        tracing::debug!(target: "cma::sandbox::worker::fenced_timeout",
            action_key = %action.as_str(),
            write_fence = rollback.lease.op_fence,
            owner_epoch = rollback.owner_epoch,
            runtime_generation = rollback.runtime_generation,
            ?cause,
            "Rollback fence confirmed"
        );
        let finality = constructed(|| fence_and_confirm(&rollback)).await?;
        let confirmed = match rollback_finality_read(finality) {
            Ok(confirmed) => confirmed,
            Err(outcome) => {
                tracing::debug!(target: "cma::sandbox::worker::fenced_timeout", action_key = %action.as_str(), "Rollback awaits quiescence");
                return Ok(outcome);
            }
        };
        let observed = self.persistence.refresh_timeout_custody(&rollback).await?;
        let current = match typed_timeout_refresh(observed) {
            Ok(current) => current,
            Err(outcome) => return Ok(outcome),
        };
        let observation = confirmed.observation();
        let key = rollback_key_request(&current, observation).map(derive_supervisor_key);
        let cause = rollback_publication_plan(
            &current,
            key.as_ref().map(|key| key.as_str()),
            observation,
            cause,
        )
        .map_err(|_| ExecError::MismatchedProof)?;
        let terminal = constructed(|| commit_r(confirmed, cause))
            .await?
            .resolve(Outcome::RolledBack);
        tracing::debug!(target: "cma::sandbox::worker::fenced_timeout", action_key = %action.as_str(), ?terminal, "Rollback publication resolved");
        Ok(terminal)
    }
}

// formal: blocked — The metrics and tracing macros are library effects. Publish one count only for a retry with a class. | fenced_timeout::driver::native_retry_counts_only_a_classified_retry
pub fn native_retry_published(class: Option<&'static str>) {
    if let Some(class) = retry_metric_class(class) {
        metrics::counter!("cma_native_create_readiness_retry_total", "class" => class).increment(1);
        tracing::info!(
            target: "cma::sandbox::worker::fenced_timeout",
            class,
            "Initial native readiness retry published; original Claim retained"
        );
    }
}

/// Build a child future in this synchronous frame and box it. The awaiting
/// async frame then holds only the box; constructing the child inline would
/// keep its by-value construction temporaries in that frame while it polls.
// formal: no decision — Build the supplied future and box it.
pub fn constructed<F: Future>(child: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(child())
}
