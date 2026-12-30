//! Eligibility and read predicates for acquiring an existing numbered Sandbox operation.

use cma_kit_mongo::integer::signed_value;
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_operation_runner::receiver::{receiver_operation_renews, ReceiverClaim, ReceiverResource};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operation_claim_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ClaimPolicy {
    Expired,
    TerminatedOwner,
    Unclaimed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimAdmission {
    Superseded,
    InvalidCustody,
    Proceed,
}

/// Refuse ineligible claim routes before checking the requested member and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures operation_claim_admission_rule(policy, current_member, current_epoch, member, epoch, result)
))]
pub fn operation_claim_admission(
    policy: ClaimPolicy,
    current_member: &str,
    current_epoch: u64,
    member: &str,
    epoch: u64,
) -> ClaimAdmission {
    let incumbent = member == current_member;
    let wrong_route = match policy {
        ClaimPolicy::Expired => false,
        ClaimPolicy::TerminatedOwner => incumbent,
        ClaimPolicy::Unclaimed => current_member != "unclaimed" || member == "unclaimed",
    };
    if wrong_route {
        ClaimAdmission::Superseded
    } else if member.is_empty()
        || (incumbent && epoch != current_epoch)
        || (!incumbent && epoch <= current_epoch)
    {
        ClaimAdmission::InvalidCustody
    } else {
        ClaimAdmission::Proceed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimLeaseRead {
    Exact(i64),
    Expired { observed: i64, at_most: i64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimRead<'a> {
    pub terminated_member: Option<&'a str>,
    pub phase: OpExecPhase,
    pub require_live_lease: bool,
    pub lease: ClaimLeaseRead,
    pub retry_due_at: i64,
}

/// Require the observed lease expiry for every route and a same-session member
/// lookup only for the terminated-owner route.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures operation_claim_read_rule(policy, current_member, phase, observed_expiry, now, &result)
))]
pub fn operation_claim_read(
    policy: ClaimPolicy,
    current_member: &str,
    phase: OpExecPhase,
    observed_expiry: i64,
    now: i64,
) -> ClaimRead<'_> {
    let (terminated_member, lease) = match policy {
        ClaimPolicy::Expired => (
            None,
            ClaimLeaseRead::Expired {
                observed: observed_expiry,
                at_most: now,
            },
        ),
        ClaimPolicy::TerminatedOwner => {
            (Some(current_member), ClaimLeaseRead::Exact(observed_expiry))
        }
        ClaimPolicy::Unclaimed => (None, ClaimLeaseRead::Exact(observed_expiry)),
    };
    ClaimRead {
        terminated_member,
        phase,
        require_live_lease: false,
        lease,
        retry_due_at: now,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimEpoch {
    Exact(u64),
    AfterReservations(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimSuccessor<'a> {
    pub replacement: Option<&'a str>,
    pub epoch: ClaimEpoch,
}

/// Keep a missing epoch missing and use the reservation floor only for a new
/// member that succeeds an existing epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures operation_claim_successor_rule(current_member, current_epoch, member, epoch, &result)
))]
pub fn operation_claim_successor<'a>(
    current_member: &str,
    current_epoch: u64,
    member: &'a str,
    epoch: u64,
) -> ClaimSuccessor<'a> {
    let incumbent = member == current_member;
    let replacement = if incumbent { None } else { Some(member) };
    let epoch = if current_epoch == 0 {
        ClaimEpoch::Exact(0)
    } else if incumbent {
        ClaimEpoch::Exact(epoch)
    } else {
        ClaimEpoch::AfterReservations(epoch)
    };
    ClaimSuccessor { replacement, epoch }
}

/// Which credential reservation can be ruled lost by a Create attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostIssuance {
    /// On takeover, only a predecessor's dispatch can have lost its reply.
    Predecessor,
    /// This attempt's issuance call has returned.
    Settled,
}

/// Enter the issuance rollback check only from the applicable executing Create.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures lost_create_issuance_admission_rule(lease, lost, allowed)
))]
pub fn admits_lost_create_issuance(lease: &ActiveOpLease, lost: LostIssuance) -> bool {
    let observed = lease.observe();
    matches!(observed.phase, OpExecPhase::Executing)
        && match lost {
            LostIssuance::Predecessor => {
                matches!(observed.kind, MajorOpKind::ClaimPreparedSandbox)
                    && observed.fence > observed.origin
            }
            LostIssuance::Settled => matches!(
                observed.kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ),
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdvancedClaim {
    pub lease: ActiveOpLease,
    pub epoch: ClaimEpoch,
}

/// Advance the actual stored predecessor and preserve the associated epoch decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures advance_operation_claim_rule(previous, &plan, now, &result)
))]
pub fn advance_operation_claim(
    previous: &ActiveOpLease,
    plan: ClaimSuccessor<'_>,
    now: i64,
) -> Option<AdvancedClaim> {
    let next = match plan.replacement {
        Some(replacement) => previous.take_over(replacement.to_string(), now),
        None => previous.reacquire_expired(now),
    };
    let Some(lease) = next else {
        return None;
    };
    Some(AdvancedClaim {
        lease,
        epoch: plan.epoch,
    })
}

/// The disposition of an incumbent renewal before any write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IncumbentRenewal {
    Mismatch,
    AtDeadline,
    Extend(i64),
}

/// Apply the executing deadline to the Domain renewal and extend only strictly.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures incumbent_renewal_plan_rule(incumbent, now, result)
))]
pub fn incumbent_renewal_plan(incumbent: &ActiveOpLease, now: i64) -> IncumbentRenewal {
    let Some(candidate) = incumbent.renew(now) else {
        return IncumbentRenewal::Mismatch;
    };
    let custody = incumbent.observe();
    let proposed = candidate.observe().until_ms;
    let expiry =
        if matches!(custody.phase, OpExecPhase::Executing) && proposed > custody.deadline_ms {
            custody.deadline_ms
        } else {
            proposed
        };
    if expiry <= custody.until_ms {
        IncumbentRenewal::AtDeadline
    } else {
        IncumbentRenewal::Extend(expiry)
    }
}

/// Confirm the exact held operation at or beyond the expiry requested by the write.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures incumbent_renewal_readback_rule(incumbent, observed, written_until, confirmed)
))]
pub fn incumbent_renewal_readback_matches(
    incumbent: ReceiverClaim<'_>,
    observed: ReceiverClaim<'_>,
    written_until: i64,
) -> bool {
    receiver_operation_renews(observed, incumbent)
        && observed.lease.observe().until_ms >= written_until
}

/// Choose the stored phases in which a displaced Sandbox lease may be expired.
#[cfg_attr(verus_keep_ghost, verus_spec(phases =>
    ensures displaced_lease_release_rule(resource, lease, phases)
))]
pub fn displaced_lease_release_phases(
    resource: ReceiverResource<'_>,
    lease: &ActiveOpLease,
) -> Option<&'static [&'static str]> {
    let held = lease.observe();
    if !matches!(resource, ReceiverResource::Sandbox) || held.owner.is_empty() {
        return None;
    }
    match held.phase {
        OpExecPhase::Executing => Some(&["executing", "fencing_rollback"]),
        OpExecPhase::FencingRollback => Some(&["fencing_rollback"]),
    }
}

/// Admit a membership query for a retained member name that is present.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures claim_termination_member_rule(member, allowed)
))]
pub fn claim_termination_member(member: &str) -> bool {
    !member.is_empty()
}

/// Issue the next lookup only when there are actual buckets or members to query.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures claim_termination_batch_rule(batch, allowed)
))]
pub fn claim_termination_batch<T>(batch: &[T]) -> bool {
    !batch.is_empty()
}

/// Use BSON null only for the legacy absent epoch and a signed value otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(stored =>
    ensures claim_write_epoch_rule(epoch, stored)
))]
pub fn claim_write_epoch(epoch: u64) -> Result<Option<i64>, ()> {
    if epoch == 0 {
        return Ok(None);
    }
    match signed_value(epoch) {
        Some(value) => Ok(Some(value)),
        None => Err(()),
    }
}

/// Confirm that the guarded write acknowledged the exact new lease fence.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures claim_write_fence_rule(successor, acknowledged, confirmed)
))]
pub fn claim_write_fence_matches(successor: &ActiveOpLease, acknowledged: u64) -> bool {
    successor.observe().fence == acknowledged
}

/// The next action retains either the original successor or the original driver error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimCommitAction<S, E> {
    Committed(S),
    ReadBack { successor: S, error: E },
    Retry(E),
    Failed(E),
}

/// Only a known abort retries; an uncertain result must be reconciled on the original session.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures claim_commit_action_rule(commit, successor, action)
))]
pub fn claim_commit_action<S, E>(
    commit: CommitResolution<E>,
    successor: S,
) -> ClaimCommitAction<S, E> {
    match commit {
        CommitResolution::Committed => ClaimCommitAction::Committed(successor),
        CommitResolution::Unknown(error) => ClaimCommitAction::ReadBack { successor, error },
        CommitResolution::Retry(error) => ClaimCommitAction::Retry(error),
        CommitResolution::Failed(error) => ClaimCommitAction::Failed(error),
    }
}

/// A successful majority read confirms the exact proposed successor as replayed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures claim_commit_readback_rule(successor, observed, result)
))]
pub fn claim_commit_readback<S, R, E>(
    successor: S,
    observed: Result<R, E>,
) -> Result<Confirmed<S>, E> {
    match observed {
        Ok(_) => Ok(Confirmed::Replayed(successor)),
        Err(error) => Err(error),
    }
}
