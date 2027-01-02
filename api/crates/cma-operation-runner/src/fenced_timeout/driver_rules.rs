//! Decisions between the shared driver's clock, custody and publication effects.

use super::driver::quiescence_evidence_matches;
use super::startup_rollback_rules::startup_worktree_rollback_matches;
use super::{
    effect_deadline, phase_b_budget_ms, rollback_fence_cause, rollback_phase, Confirmed,
    OperationContext, Outcome, QuiescenceEvidence, RollbackCause,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("driver_rules_spec.rs");

/// All identity fields that feed the existing deterministic supervisor key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuiescenceKeyFields<'a> {
    pub resource: &'a str,
    pub operation: &'a str,
    pub originating_fence: u64,
    pub action: &'static str,
}

/// Rule — Bind the rollback action to the exact admitted operation, resource and original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiescence_key_fields_result(ctx, result)))]
pub fn quiescence_key_fields(ctx: &OperationContext) -> QuiescenceKeyFields<'_> {
    let lease = ctx.lease.observe();
    QuiescenceKeyFields {
        resource: ctx.resource_id(),
        operation: lease.id,
        originating_fence: lease.origin,
        action: ctx.quiescence_target.rollback_action(),
    }
}

/// Rule — Request the rollback digest only after the durable rollback phase has been fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiescence_match_key_result(ctx, result)))]
pub fn quiescence_match_key(ctx: &OperationContext) -> Option<QuiescenceKeyFields<'_>> {
    if rollback_phase(ctx.lease.observe().phase) {
        Some(quiescence_key_fields(ctx))
    } else {
        None
    }
}

/// Rule — A proof must match the digest of the fenced context and every required authority and finality observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiescence_proof_result(ctx, key, evidence, result)))]
pub fn quiescence_proof_matches(
    ctx: &OperationContext,
    key: Option<&str>,
    evidence: &QuiescenceEvidence,
) -> bool {
    match key {
        Some(key) => quiescence_evidence_matches(ctx, key, evidence),
        None => false,
    }
}

/// The original proof data carried by a rollback receipt. The paired receipt payload is unchanged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RollbackObservation<'a> {
    Quiescence(&'a QuiescenceEvidence),
    StartupWorktree {
        effect_key: &'a str,
        request_digest: &'a [u8],
        detail: &'a str,
    },
}

/// Rule — A rollback digest request is exact for the evidence kind, using the original Open action only for a fenced StartAgent checkout refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_key_request_result(ctx, observation, result)))]
pub fn rollback_key_request<'a>(
    ctx: &'a OperationContext,
    observation: RollbackObservation<'_>,
) -> Option<QuiescenceKeyFields<'a>> {
    match observation {
        RollbackObservation::Quiescence(_) => quiescence_match_key(ctx),
        RollbackObservation::StartupWorktree { .. } => {
            let lease = ctx.lease.observe();
            if !matches!(lease.kind, MajorOpKind::StartAgent) || !rollback_phase(lease.phase) {
                return None;
            }
            Some(QuiescenceKeyFields {
                resource: ctx.resource_id(),
                operation: lease.id,
                originating_fence: lease.origin,
                action: "open_agent_complete",
            })
        }
    }
}

/// Rule — Compare the exact typed receipt with the fresh custody and its context-bound digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_observation_result(ctx, key, observation, result)))]
pub fn rollback_observation_matches(
    ctx: &OperationContext,
    key: Option<&str>,
    observation: RollbackObservation<'_>,
) -> bool {
    match observation {
        RollbackObservation::Quiescence(evidence) => quiescence_proof_matches(ctx, key, evidence),
        RollbackObservation::StartupWorktree {
            effect_key,
            request_digest,
            detail,
        } => {
            let Some(key) = key else {
                return false;
            };
            let lease = ctx.lease.observe();
            startup_worktree_rollback_matches(
                lease.kind,
                lease.phase,
                key,
                effect_key,
                request_digest,
                detail,
            )
        }
    }
}

/// The next effect at guard entry, before polling the forward future.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutEntry {
    BeginRollback(Option<RollbackCause>),
    ReadWall,
    Poll { deadline_ms: i64, remaining_ms: u64 },
}

/// Rule — An existing rollback wins before any clock read; an executing operation polls only strictly before its effect deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_entry_result(phase, kind, hard_deadline_ms, now_ms, result)))]
pub fn timeout_entry(
    phase: OpExecPhase,
    kind: MajorOpKind,
    hard_deadline_ms: i64,
    now_ms: Option<i64>,
) -> TimeoutEntry {
    if rollback_phase(phase) {
        return TimeoutEntry::BeginRollback(None);
    }
    let Some(now_ms) = now_ms else {
        return TimeoutEntry::ReadWall;
    };
    let deadline_ms = effect_deadline(kind, hard_deadline_ms);
    match phase_b_budget_ms(now_ms, deadline_ms) {
        Some(remaining_ms) => TimeoutEntry::Poll {
            deadline_ms,
            remaining_ms,
        },
        None => TimeoutEntry::BeginRollback(Some(RollbackCause::Deadline)),
    }
}

/// The timer library could not represent the admitted expiry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTimerDeadline;

/// Rule — Use the exact representable monotonic expiry or refuse the operation before polling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_timer_result(observed, result)))]
pub fn timeout_timer<T>(observed: Option<T>) -> Result<T, InvalidTimerDeadline> {
    match observed {
        Some(expires) => Ok(expires),
        None => Err(InvalidTimerDeadline),
    }
}

/// Rule — A monotonic duration expressed in milliseconds saturates at the signed storage maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_delay_ms_result(observed, result)))]
pub fn timeout_delay_ms(observed: u128) -> i64 {
    if observed > i64::MAX as u128 {
        i64::MAX
    } else {
        observed as i64
    }
}

/// Actions that may follow a durable retry disposition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryPublication<'a> {
    Confirmed {
        class: Option<&'a str>,
        outcome: Outcome,
    },
    Refused(Outcome),
}

/// Rule — Only an applied or replayed retry authorizes its recorded metric class and a wake calculation; refusals return the exact outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_publication_result(observed, class, result)))]
pub fn retry_publication<'a>(
    observed: Confirmed<()>,
    class: Option<&'a str>,
) -> RetryPublication<'a> {
    match observed {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => RetryPublication::Confirmed {
            class,
            outcome: Outcome::RetryScheduled,
        },
        Confirmed::StaleFence => RetryPublication::Refused(Outcome::StaleFence),
        Confirmed::Superseded => RetryPublication::Refused(Outcome::Superseded),
    }
}

/// Rule — A retry wake uses the exact checked monotonic instant and committed wall timestamp, or no wake when it cannot be represented.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_wake_plan_result(observed, ready_at_ms, result)))]
pub fn retry_wake_plan<T>(observed: Option<T>, ready_at_ms: i64) -> Option<(T, i64)> {
    match observed {
        Some(wake) => Some((wake, ready_at_ms)),
        None => None,
    }
}

/// Rule — A classified retry emits the class verbatim; an unclassified retry emits nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_metric_class_result(class, result)))]
pub fn retry_metric_class(class: Option<&str>) -> Option<&str> {
    class
}

/// Rule — Only a confirmed fence advances the exact refreshed context with the original cause into rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fenced_rollback_plan_result(observed, current, result)))]
pub fn fenced_rollback_plan<C>(
    observed: Confirmed<RollbackCause>,
    current: C,
) -> Result<(C, OpExecPhase, RollbackCause), Outcome> {
    match rollback_fence_cause(observed) {
        Ok(cause) => Ok((current, OpExecPhase::FencingRollback, cause)),
        Err(outcome) => Err(outcome),
    }
}

/// A mismatch between finality evidence and the reread custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollbackProofMismatch;

/// Rule — Publish only when the exact typed proof matches the just-reread custody; preserve the confirmed original cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_publication_plan_result(ctx, key, observation, cause, result)))]
pub fn rollback_publication_plan(
    ctx: &OperationContext,
    key: Option<&str>,
    observation: RollbackObservation<'_>,
    cause: RollbackCause,
) -> Result<RollbackCause, RollbackProofMismatch> {
    if rollback_observation_matches(ctx, key, observation) {
        Ok(cause)
    } else {
        Err(RollbackProofMismatch)
    }
}

/// Custody reported by the persistence adapter before a guarded step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TimeoutCustodyRefresh<C = OperationContext> {
    Current(C),
    Missing,
    StaleFence,
}

/// Rule — An optional legacy refresh carries its exact context or missing custody. It cannot report a stale fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_timeout_refresh_result(observed, result)))]
pub fn optional_timeout_refresh<C>(observed: Option<C>) -> TimeoutCustodyRefresh<C> {
    match observed {
        Some(context) => TimeoutCustodyRefresh::Current(context),
        None => TimeoutCustodyRefresh::Missing,
    }
}

/// Rule — Carry the exact current context forward and preserve the difference between missing custody and a higher write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures typed_timeout_refresh_result(observed, result)))]
pub fn typed_timeout_refresh<C>(observed: TimeoutCustodyRefresh<C>) -> Result<C, Outcome> {
    match observed {
        TimeoutCustodyRefresh::Current(context) => Ok(context),
        TimeoutCustodyRefresh::Missing => Err(Outcome::Superseded),
        TimeoutCustodyRefresh::StaleFence => Err(Outcome::StaleFence),
    }
}
