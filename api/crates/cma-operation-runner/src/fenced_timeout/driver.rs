//! Timeout fencing shared by Sandbox, Workspace, and Agent operations.

use std::{error::Error, future::Future, time::Duration};

use crate::{
    ownership::OwnerIdentity, receiver::startup_receiver_owner_matches, workspace::valid_hex,
};

use super::context::projected_provider_object;
use super::{
    effect_deadline, phase_b_action, phase_b_budget_ms, retry_timestamp,
    rollback_authority_matches, rollback_cause_applies, rollback_phase,
    rollback_target_is_quiescent, wall_budget_open, PhaseBAction, RollbackAllocation,
    RollbackAuthority, RollbackCauseKind, RollbackFinality, RollbackReceiver,
    START_AGENT_ROLLBACK_HEADROOM_MS,
};
use super::{OperationContext, QuiescenceTarget, StartupReadyAction};
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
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
    fn matches(&self, context: &OperationContext) -> bool;
}

impl RollbackConfirmation for QuiescenceProof {
    // formal: core — Delegate to the proof's own contextual evidence check. | fenced_timeout::driver::quiescence_evidence_matches
    fn matches(&self, context: &OperationContext) -> bool {
        QuiescenceProof::matches(self, context)
    }
}

impl<T> RollbackConfirmation for (QuiescenceProof, T) {
    // formal: core — Only the paired proof supplies the rollback evidence. | fenced_timeout::driver::quiescence_evidence_matches
    fn matches(&self, context: &OperationContext) -> bool {
        self.0.matches(context)
    }
}

impl QuiescenceProof {
    // formal: core — Carry the supplied evidence only when it matches the exact rollback context. | fenced_timeout::driver::quiescence_evidence_matches
    pub fn confirm(ctx: &OperationContext, evidence: QuiescenceEvidence) -> Option<Self> {
        let proof = Self(evidence);
        proof.matches(ctx).then_some(proof)
    }

    // formal: no decision — Borrow the evidence held by the proof.
    pub fn observation(&self) -> &QuiescenceEvidence {
        &self.0
    }

    // formal: core — Derive the existing opaque effect key only in the fencing phase, then check all exact evidence against that key. | fenced_timeout::driver::quiescence_evidence_matches
    pub fn matches(&self, ctx: &OperationContext) -> bool {
        let Some(key) = rollback_phase(ctx.lease.phase).then(|| ctx.quiescence_key()) else {
            return false;
        };
        quiescence_evidence_matches(ctx, key.as_str(), self.observation())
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

/// Rule — A retained Worktree refusal can settle only StartAgent while its operation fences rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_worktree_rollback_scope_result(kind, phase, result)))]
pub fn startup_worktree_rollback_scope(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::StartAgent) && rollback_phase(phase)
}

/// Rule — Accept a retained Worktree refusal only for the exact Open key with a valid request pin and recorded detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_worktree_rollback_evidence_result(open_key, effect_key, request_pin, detail, result)))]
pub fn startup_worktree_rollback_evidence(
    open_key: &str,
    effect_key: &str,
    request_pin: &str,
    detail: &str,
) -> bool {
    effect_key == open_key && valid_hex(request_pin, false) && !detail.is_empty()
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

/// The two Ready publication failures reported as unavailable by the Store adapter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupReadyRefusal {
    Aborted,
    Unresolved,
}

/// Rule — The first Ready commit applies, replay stays replayed, and each refusal keeps its exact outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_confirmation_result(action, result)))]
pub fn startup_ready_confirmation(action: StartupReadyAction) -> Result<Confirmed<()>, StartupReadyRefusal> {
    match action {
        StartupReadyAction::ActivateThenNotify => Ok(Confirmed::Applied(())),
        StartupReadyAction::Activate => Ok(Confirmed::Replayed(())),
        StartupReadyAction::StaleFence => Ok(Confirmed::StaleFence),
        StartupReadyAction::Superseded => Ok(Confirmed::Superseded),
        StartupReadyAction::ReportAborted => Err(StartupReadyRefusal::Aborted),
        StartupReadyAction::ReportUnresolved => Err(StartupReadyRefusal::Unresolved),
    }
}

/// Rule — Only a committed readback under current scope can replay the observed receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_readback_confirmation_result(commit, scope_current, receipt, result)))]
pub fn startup_readback_confirmation<T, E>(
    commit: CommitResolution<E>,
    scope_current: bool,
    receipt: T,
) -> Option<Confirmed<T>> {
    match commit {
        CommitResolution::Committed if scope_current => Some(Confirmed::Replayed(receipt)),
        CommitResolution::Committed => Some(Confirmed::Superseded),
        CommitResolution::Retry(_) | CommitResolution::Unknown(_) | CommitResolution::Failed(_) => None,
    }
}

/// How to close the startup snapshot after reading the pinned Open witness.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupSnapshotAction<E> {
    ConfirmReplay,
    Abort(Result<Confirmed<()>, E>),
}

/// Rule — Commit only the exact readback witness. Otherwise abort before returning the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_snapshot_action_result(observation, result)))]
pub fn startup_snapshot_action<E>(
    observation: Result<Confirmed<()>, E>,
) -> StartupSnapshotAction<E> {
    if matches!(&observation, Ok(Confirmed::Replayed(_))) {
        StartupSnapshotAction::ConfirmReplay
    } else {
        StartupSnapshotAction::Abort(observation)
    }
}

/// A refusal to send Open after attempting to pin its request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenPinRefusal<E> {
    StaleFence,
    Superseded,
    Store(E),
}

/// Refusal before the startup worker constructs the numbered Open request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenMaterialRefusal<E> {
    StaleFence,
    Store(E),
}

/// The originating fence available to an executing startup claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenOrigin {
    NotExecuting,
    Corrupt,
    Use(u64),
}

/// Rule — Open uses the recorded positive originating fence within the executing claim's authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_origin_result(lease, result)))]
pub fn startup_open_origin(lease: &LeaseObservation<'_>) -> StartupOpenOrigin {
    if !matches!(lease.phase, OpExecPhase::Executing) {
        StartupOpenOrigin::NotExecuting
    } else if lease.origin == 0 || lease.origin > lease.fence {
        StartupOpenOrigin::Corrupt
    } else {
        StartupOpenOrigin::Use(lease.origin)
    }
}

/// Rule — The Store fence read must address the startup claim's exact resource, operation and receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_store_context_result(context, observed, receiver_epoch, agent, claim, claim_epoch, result)))]
pub fn startup_store_context_matches(
    context: &str,
    observed: &LeaseObservation<'_>,
    receiver_epoch: u64,
    agent: &str,
    claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>,
) -> bool {
    context == agent
        && observed.fence == claim.fence
        && observed.id == claim.id
        && claim_epoch == Some(receiver_epoch)
}

/// Rule — The retained Store update requires the owner token for the exact Agent, member and receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_store_owner_result(owner, agent, claim, claim_epoch, result)))]
pub fn startup_store_owner_matches(
    owner: OwnerIdentity<'_>,
    agent: &str,
    claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>,
) -> bool {
    startup_receiver_owner_matches(owner, agent, claim_epoch) && owner.instance_id == claim.owner
}

/// The ownership write result and, on success, the following authority sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupOwnerWrite<E> {
    Written { authority_current: bool },
    Conflict,
    Failed(E),
}

/// Rule — Only a successful ownership write with current authority applies. Conflict supersedes and other errors survive unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_owner_write_confirmation_result(observed, result)))]
pub fn startup_owner_write_confirmation<E>(
    observed: StartupOwnerWrite<E>,
) -> Result<Confirmed<()>, E> {
    match observed {
        StartupOwnerWrite::Written { authority_current: true } => Ok(Confirmed::Applied(())),
        StartupOwnerWrite::Written { authority_current: false } | StartupOwnerWrite::Conflict => {
            Ok(Confirmed::Superseded)
        }
        StartupOwnerWrite::Failed(error) => Err(error),
    }
}

/// Rule — Only an applied startup transition may commit with its exact witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_write_witness_result(confirmation, witness, result)))]
pub fn startup_write_witness<W>(
    confirmation: Confirmed<()>,
    witness: W,
) -> ((Confirmed<()>, Option<W>), bool) {
    if matches!(confirmation, Confirmed::Applied(())) {
        ((confirmation, Some(witness)), true)
    } else {
        ((confirmation, None), false)
    }
}

/// The stored identity fields observed before pinning the startup Open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupOpenPinFields<B> {
    Initial,
    Pinned { payload: B, provenance: B },
    Corrupt,
}

/// Rule — An initial Open needs all three fields absent. An existing Open needs the exact pair of identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_pin_fields_result(payload, provenance, resolved_skills, result)))]
pub fn startup_open_pin_fields<B, S>(
    payload: Option<B>,
    provenance: Option<B>,
    resolved_skills: Option<S>,
) -> StartupOpenPinFields<B> {
    match (payload, provenance, resolved_skills) {
        (None, None, None) => StartupOpenPinFields::Initial,
        (Some(payload), Some(provenance), _) => StartupOpenPinFields::Pinned { payload, provenance },
        _ => StartupOpenPinFields::Corrupt,
    }
}

/// Settlement evidence from the existing startup transaction driver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupTransactionOutcome<T, E> {
    Settled(T),
    Unknown(T, E),
    Exhausted(E),
    Deadline,
}

/// The effect that follows an attempted startup write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupWriteCompletion<T, W, E> {
    Confirmed(Confirmed<T>),
    Readback(W),
    DriverError(E),
    Deadline,
}

/// Rule — An unknown startup commit can request readback only with its exact witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_write_completion_result(attempt, result)))]
pub fn startup_write_completion<T, W, E>(
    attempt: StartupTransactionOutcome<(Confirmed<T>, Option<W>), E>,
) -> StartupWriteCompletion<T, W, E> {
    match attempt {
        StartupTransactionOutcome::Settled((confirmation, _)) => {
            StartupWriteCompletion::Confirmed(confirmation)
        }
        StartupTransactionOutcome::Unknown((_, Some(witness)), _) => {
            StartupWriteCompletion::Readback(witness)
        }
        StartupTransactionOutcome::Exhausted(error)
        | StartupTransactionOutcome::Unknown((_, None), error) => {
            StartupWriteCompletion::DriverError(error)
        }
        StartupTransactionOutcome::Deadline => StartupWriteCompletion::Deadline,
    }
}

/// The outcome of a startup read that requires a settled transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupReadCompletion<T, E> {
    Settled(T),
    DriverError(E),
    Deadline,
}

/// Rule — Only a settled startup read supplies its value. An unknown or exhausted read returns its original driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_read_completion_result(attempt, result)))]
pub fn startup_read_completion<T, E>(
    attempt: StartupTransactionOutcome<T, E>,
) -> StartupReadCompletion<T, E> {
    match attempt {
        StartupTransactionOutcome::Settled(value) => StartupReadCompletion::Settled(value),
        StartupTransactionOutcome::Unknown(_, error) | StartupTransactionOutcome::Exhausted(error) => {
            StartupReadCompletion::DriverError(error)
        }
        StartupTransactionOutcome::Deadline => StartupReadCompletion::Deadline,
    }
}

/// Rule — Return the exact rollback lease only while the sampled scope is current.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_rollback_lease_in_scope_result(lease, scope_current, result)))]
pub fn startup_rollback_lease_in_scope<L>(lease: L, scope_current: bool) -> Option<L> {
    if scope_current { Some(lease) } else { None }
}

/// Rule — Preserve the fence confirmation and attach the exact rollback cause only to apply or replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_confirm_rollback_cause_result(observed, cause, result)))]
pub fn startup_confirm_rollback_cause(
    observed: Confirmed<()>,
    cause: RollbackCause,
) -> Confirmed<RollbackCause> {
    match observed {
        Confirmed::Applied(()) => Confirmed::Applied(cause),
        Confirmed::Replayed(()) => Confirmed::Replayed(cause),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    }
}

/// Clock predicate for the fenced startup row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupLeaseTiming {
    Executing,
    ExecutionExpired,
    RollingBack,
}

/// Deadline comparison applied in addition to the live startup lease check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupDeadlineGuard {
    BeforeDeadline,
    AtOrAfter { headroom_ms: i64 },
}

/// Rule — Execution needs a future deadline. Expiry uses inclusive rollback headroom. Rollback needs no additional deadline guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_deadline_guard_result(timing, result)))]
pub fn startup_deadline_guard(timing: StartupLeaseTiming) -> Option<StartupDeadlineGuard> {
    match timing {
        StartupLeaseTiming::Executing => Some(StartupDeadlineGuard::BeforeDeadline),
        StartupLeaseTiming::ExecutionExpired => Some(StartupDeadlineGuard::AtOrAfter {
            headroom_ms: START_AGENT_ROLLBACK_HEADROOM_MS,
        }),
        StartupLeaseTiming::RollingBack => None,
    }
}

/// Existing startup fence admission and the exact data for a new rollback marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRollbackAdmission {
    Superseded,
    Conflict,
    Write {
        cause: RollbackCause,
        timing: StartupLeaseTiming,
        retain_failure_evidence: bool,
    },
}

/// Rule — A startup fence uses expiry only for a deadline, and retains failure evidence only for an effect refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_rollback_admission_result(requested, result)))]
pub fn startup_rollback_admission(requested: Option<RollbackCause>) -> StartupRollbackAdmission {
    match requested {
        None => StartupRollbackAdmission::Superseded,
        Some(RollbackCause::CreateCredentialExpiry) => StartupRollbackAdmission::Conflict,
        Some(RollbackCause::Deadline) => StartupRollbackAdmission::Write {
            cause: RollbackCause::Deadline,
            timing: StartupLeaseTiming::ExecutionExpired,
            retain_failure_evidence: false,
        },
        Some(RollbackCause::EffectRefused) => StartupRollbackAdmission::Write {
            cause: RollbackCause::EffectRefused,
            timing: StartupLeaseTiming::Executing,
            retain_failure_evidence: true,
        },
    }
}

/// Rule — A rolling-back startup filter addresses the rollback phase. Both execution filters address execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_lease_phase_result(timing, result)))]
pub fn startup_lease_phase(timing: StartupLeaseTiming) -> OpExecPhase {
    match timing {
        StartupLeaseTiming::Executing | StartupLeaseTiming::ExecutionExpired => OpExecPhase::Executing,
        StartupLeaseTiming::RollingBack => OpExecPhase::FencingRollback,
    }
}

/// The retained failure evidence selected for a startup rollback marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRollbackFailureEvidence<W, S> {
    Worktree(W),
    Skill(S),
    None,
}

/// Rule — Retain the exact Worktree refusal if present, otherwise retain the exact skill failure if present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_rollback_failure_evidence_result(worktree, skill, result)))]
pub fn startup_rollback_failure_evidence<W, S>(
    worktree: Option<W>,
    skill: Option<S>,
) -> StartupRollbackFailureEvidence<W, S> {
    match (worktree, skill) {
        (Some(refusal), _) => StartupRollbackFailureEvidence::Worktree(refusal),
        (None, Some(failure)) => StartupRollbackFailureEvidence::Skill(failure),
        (None, None) => StartupRollbackFailureEvidence::None,
    }
}

/// Rule — Only a current or replayed startup fence may read the stored rollback state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_rollback_custody_refusal_result(observed, result)))]
pub fn startup_rollback_custody_refusal(observed: Confirmed<()>) -> Option<Confirmed<RollbackCause>> {
    match observed {
        Confirmed::StaleFence => Some(Confirmed::StaleFence),
        Confirmed::Superseded => Some(Confirmed::Superseded),
        Confirmed::Applied(()) | Confirmed::Replayed(()) => None,
    }
}

/// Rule — Only an applied Store fence may start an Open pin, retry write or rollback lease read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_fence_allows_effect_result(observed, result)))]
pub fn startup_fence_allows_effect(observed: Confirmed<()>) -> bool {
    matches!(observed, Confirmed::Applied(()))
}

/// Rule — Return the original retained rollback cause and commit only under current scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_retained_rollback_result(previous, scope_current, result)))]
pub fn startup_retained_rollback(
    previous: RollbackCause,
    scope_current: bool,
) -> (Confirmed<RollbackCause>, bool) {
    if scope_current {
        (Confirmed::Applied(previous), true)
    } else {
        (Confirmed::Superseded, false)
    }
}

/// Rule — A startup retry may be recorded at or before the exact lease deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_retry_within_deadline_result(ready_at_ms, deadline_ms, result)))]
pub fn startup_retry_within_deadline(ready_at_ms: i64, deadline_ms: i64) -> bool {
    ready_at_ms <= deadline_ms
}

/// The Store path selected for a startup retry after the current scope check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupRetryAdmission {
    Hold(i64),
    Schedule(i64),
}

/// Rule — A recorded startup hold supplies its exact wake time before the ordinary retry deadline check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_retry_admission_result(hold, ready_at_ms, result)))]
pub fn startup_retry_admission(
    hold: Option<i64>,
    ready_at_ms: i64,
) -> StartupRetryAdmission {
    match hold {
        Some(not_before_ms) => StartupRetryAdmission::Hold(not_before_ms),
        None => StartupRetryAdmission::Schedule(ready_at_ms),
    }
}

/// Attempt values for the retry predicate, update and readback witness.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct StartupRetryAttempt {
    pub current: i64,
    pub increment: i64,
    pub next: i64,
}

/// Rule — A guarded startup retry matches the current count and advances it once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_retry_attempt_result(attempt, result)))]
pub fn startup_retry_attempt(attempt: u32) -> StartupRetryAttempt {
    let current = i64::from(attempt);
    let increment = 1;
    StartupRetryAttempt { current, increment, next: current + increment }
}

/// Rule — Only a successful read with pinned Open material may proceed to the live scope check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_material_result(observed, result)))]
pub fn require_startup_open_material<M, E>(
    observed: Result<Option<M>, E>,
) -> Result<M, StartupOpenMaterialRefusal<E>> {
    match observed {
        Ok(Some(material)) => Ok(material),
        Ok(None) => Err(StartupOpenMaterialRefusal::StaleFence),
        Err(error) => Err(StartupOpenMaterialRefusal::Store(error)),
    }
}

/// Rule — Only durable apply or replay of the Open pin permits dispatch. Retain the exact custody refusal or store error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_pin_result(written, result)))]
pub fn require_startup_open_pin<E>(
    written: Result<Confirmed<()>, E>,
) -> Result<(), StartupOpenPinRefusal<E>> {
    match written {
        Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => Ok(()),
        Ok(Confirmed::StaleFence) => Err(StartupOpenPinRefusal::StaleFence),
        Ok(Confirmed::Superseded) => Err(StartupOpenPinRefusal::Superseded),
        Err(error) => Err(StartupOpenPinRefusal::Store(error)),
    }
}

/// What the sign-in notice reader does after the store acknowledges publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupNoticeAction {
    WaitForOpen,
    StaleFence,
    Superseded,
}

/// Rule — A committed or replayed sign-in notice stops notice polling while Open is pending. Refusals retain their exact custody result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_notice_action_result(confirmation, result)))]
pub fn startup_notice_action(confirmation: Confirmed<()>) -> StartupNoticeAction {
    match confirmation {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => StartupNoticeAction::WaitForOpen,
        Confirmed::StaleFence => StartupNoticeAction::StaleFence,
        Confirmed::Superseded => StartupNoticeAction::Superseded,
    }
}

/// Runtime identity and authority pinned to the numbered Agent-slot effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupAgentSlot<'a> {
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub slot: &'a str,
    pub authority_fence: u64,
}

/// Rule — Only an Agent-slot target exposes its exact pinned runtime, boot, slot and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_agent_slot_result(target, result)))]
pub fn startup_agent_slot(target: &QuiescenceTarget) -> Option<StartupAgentSlot<'_>> {
    match target {
        QuiescenceTarget::AgentSlot {
            runtime_id, boot_id, slot, authority_fence,
        } => Some(StartupAgentSlot {
            runtime_id: runtime_id.as_str(),
            boot_id: boot_id.as_str(),
            slot: slot.as_str(),
            authority_fence: *authority_fence,
        }),
        _ => None,
    }
}

/// The plan for a reserved startup purge after sampling live scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupPurgeReservation<Plan> {
    Wait,
    Use(Plan),
    Superseded,
}

/// Rule — Reject a lost scope before interpreting reservation presence. Within scope, use only the exact reserved plan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_purge_reservation_result(plan, scope_current, result)))]
pub fn startup_purge_reservation<Plan>(
    plan: Option<Plan>,
    scope_current: bool,
) -> StartupPurgeReservation<Plan> {
    if !scope_current {
        return StartupPurgeReservation::Superseded;
    }
    match plan {
        Some(plan) => StartupPurgeReservation::Use(plan),
        None => StartupPurgeReservation::Wait,
    }
}

/// The next step after rereading startup custody for a reserved purge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupPurgeCustody {
    StaleFence,
    ReadScope,
    Superseded,
    Send,
}

/// Rule — Only present custody may sample scope. Send only after confirming that scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_purge_custody_result(custody, scope_current, result)))]
pub fn startup_purge_custody<C>(
    custody: &Option<C>,
    scope_current: Option<bool>,
) -> StartupPurgeCustody {
    if custody.is_none() {
        return StartupPurgeCustody::StaleFence;
    }
    match scope_current {
        None => StartupPurgeCustody::ReadScope,
        Some(false) => StartupPurgeCustody::Superseded,
        Some(true) => StartupPurgeCustody::Send,
    }
}

/// What the startup worker can do after a purge read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupPurgeAction<P> {
    WaitForProof,
    UseProof(P),
    StaleFence,
    Superseded,
}

/// Rule — Only an applied or replayed purge supplies rollback proof. Missing proof waits and each custody refusal keeps its outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_purge_action_result(observed, result)))]
pub fn startup_purge_action<P>(observed: Option<Confirmed<P>>) -> StartupPurgeAction<P> {
    match observed {
        None => StartupPurgeAction::WaitForProof,
        Some(Confirmed::Applied(proof) | Confirmed::Replayed(proof)) => {
            StartupPurgeAction::UseProof(proof)
        }
        Some(Confirmed::StaleFence) => StartupPurgeAction::StaleFence,
        Some(Confirmed::Superseded) => StartupPurgeAction::Superseded,
    }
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

/// Rule — A driver refuses custody only for a stale fence or superseded scope.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures outcome_custody_refusal(outcome, refused)))]
pub fn outcome_refuses_custody(outcome: Outcome) -> bool {
    match outcome {
        Outcome::StaleFence | Outcome::Superseded => true,
        Outcome::Published
        | Outcome::RolledBack
        | Outcome::RetryScheduled
        | Outcome::AwaitingQuiescence => false,
    }
}

/// The result that takes precedence after the startup driver finishes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupAttemptCompletion<S> {
    Stopped(S),
    Finish(Outcome),
}

/// Rule — Return the exact recorded stop before considering the driver's outcome for Ready attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_attempt_completion_result(stopped, outcome, result)))]
pub fn startup_attempt_completion<S>(stopped: Option<S>, outcome: Outcome) -> StartupAttemptCompletion<S> {
    match stopped {
        Some(result) => StartupAttemptCompletion::Stopped(result),
        None => StartupAttemptCompletion::Finish(outcome),
    }
}

/// Rule — Record the original Ready receipt only after durable apply or replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_receipt_recording(receipt, confirmation, result)))]
pub fn startup_receipt_to_record<T>(receipt: T, confirmation: Confirmed<()>) -> Option<T> {
    match confirmation {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => Some(receipt),
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

/// Rule — Attach only the original startup receipt after confirmed publication under current scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_attachment_result(receipt, scope_current, outcome, result)))]
pub fn startup_receipt_to_attach<T>(receipt: &T, scope_current: bool, outcome: Outcome) -> Option<&T> {
    if scope_current && matches!(outcome, Outcome::Published) {
        Some(receipt)
    } else {
        None
    }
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
    // formal: blocked — Run the attempt until its deadline and carry out the selected action. | Tokio timer and async store and provider ports | Decided by fenced_timeout::phase_b_action, fenced_timeout::driver::refreshed_timeout_custody, fenced_timeout::driver::rollback_fence_cause and fenced_timeout::driver::rollback_finality_read. | fenced_timeout::driver::rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication
    pub async fn run<T, R: RollbackConfirmation>(
        &self,
        ctx: &OperationContext,
        phase_b: impl Future<Output = Result<T, PhaseBError>>,
        fence_and_confirm: impl AsyncFnOnce(&OperationContext) -> Result<Option<R>, ExecError<E>>,
        commit_c: impl AsyncFnOnce(T) -> Result<Confirmed<()>, E>,
        commit_r: impl AsyncFnOnce(R, RollbackCause) -> Result<Confirmed<()>, E>,
    ) -> Result<Outcome, ExecError<E>> {
        let deadline = effect_deadline(ctx.lease.op_kind, ctx.lease.deadline_at_ms);
        let cause = 'rollback: {
            if rollback_phase(ctx.lease.phase) {
                break 'rollback None;
            }
            let Some(remaining_ms) = phase_b_budget_ms((self.now_ms)(), deadline) else {
                break 'rollback Some(RollbackCause::Deadline);
            };
            let expires = Instant::now()
                .checked_add(Duration::from_millis(remaining_ms))
                .ok_or(ExecError::InvalidDeadline)?;
            let effect = tokio::time::timeout_at(expires, phase_b).await;
            let now = (self.now_ms)();
            let local_remaining_ns = wall_budget_open(now, deadline)
                .then(|| expires.saturating_duration_since(Instant::now()).as_nanos());
            let ms = |duration: Duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
            let (ready_at, class) =
                match phase_b_action(effect.ok(), now, deadline, local_remaining_ns) {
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
            let observed = self.persistence.refresh_incarnation(ctx).await?;
            let current = match refreshed_timeout_custody(observed) {
                Ok(current) => current,
                Err(outcome) => return Ok(outcome),
            };
            let scheduled = self.persistence.schedule_retry(&current, ready_at).await?;
            if scheduled.confirms_retry() {
                native_retry_published(class);
                let wait = Duration::from_millis(retry_wake_ms(ready_at, (self.now_ms)()));
                if let Some(wake) = Instant::now().checked_add(wait) {
                    self.persistence.arm_retry_wake(wake, ready_at);
                }
            }
            return Ok(scheduled.resolve(Outcome::RetryScheduled));
        };
        let observed = self.persistence.refresh_incarnation(ctx).await?;
        let current = match refreshed_timeout_custody(observed) {
            Ok(current) => current,
            Err(outcome) => return Ok(outcome),
        };
        let fence = self.persistence.mark_fencing_rollback(&current, cause).await?;
        let cause = match rollback_fence_cause(fence) {
            Ok(cause) => cause,
            Err(outcome) => return Ok(outcome),
        };
        let mut rollback = current;
        rollback.lease.phase = OpExecPhase::FencingRollback;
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
        let observed = self.persistence.refresh_incarnation(&rollback).await?;
        let current = match refreshed_timeout_custody(observed) {
            Ok(current) => current,
            Err(outcome) => return Ok(outcome),
        };
        if !confirmed.matches(&current) {
            return Err(ExecError::MismatchedProof);
        }
        let terminal = constructed(|| commit_r(confirmed, cause))
            .await?
            .resolve(Outcome::RolledBack);
        tracing::debug!(target: "cma::sandbox::worker::fenced_timeout", action_key = %action.as_str(), ?terminal, "Rollback publication resolved");
        Ok(terminal)
    }
}

// formal: blocked — The metrics and tracing macros are library effects. Publish one count only for a retry with a class. | fenced_timeout::driver::native_retry_counts_only_a_classified_retry
pub fn native_retry_published(class: Option<&'static str>) {
    if let Some(class) = class {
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
