//! Rules for claiming, renewing and releasing one held operation.

use super::phase_write_rules::{phase_next, PhaseNext, PhaseResult};
use cma_kit_mongo::guarded::PreemptionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operation_claim_rules_spec.rs");

/// Why a member may claim an operation that a lease still names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimPolicy {
    Expired,
    TerminatedOwner,
    Unclaimed,
}

/// Whose reservation of a Create's credential dispatch may be ruled lost.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostIssuance {
    /// Claim qualification after takeover: only a predecessor's reservation, so
    /// the claimant's own dispatch is never ruled on while it may be in flight.
    Predecessor,
    /// The caller's issuance call for this attempt has returned: no attempt
    /// still holds the dispatch, whoever reserved it.
    Settled,
}

/// Rule — The death of a holder admits only another member. An unowned operation admits only a named member.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures claim_policy_rule(policy, holder, member, admitted)))]
pub fn claim_policy_admits(policy: ClaimPolicy, holder: &str, member: &str) -> bool {
    match policy {
        ClaimPolicy::Expired => true,
        ClaimPolicy::TerminatedOwner => member != holder,
        ClaimPolicy::Unclaimed => holder == "unclaimed" && member != "unclaimed",
    }
}

/// Rule — The holder claims under its own epoch and another member under a higher one. A claim without a member has no custody.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures claim_custody_rule(holder, member, held_epoch, epoch, admitted)))]
pub fn claim_custody_admitted(holder: &str, member: &str, held_epoch: u64, epoch: u64) -> bool {
    if member.is_empty() {
        return false;
    }
    if member == holder {
        epoch == held_epoch
    } else {
        epoch > held_epoch
    }
}

/// Rule — Only a claim by reason of expiry waits until the lease has run out.
#[cfg_attr(verus_keep_ghost, verus_spec(cutoff => ensures claim_cutoff_rule(policy, now_ms, cutoff)))]
pub fn claim_cutoff(policy: ClaimPolicy, now_ms: i64) -> Option<i64> {
    match policy {
        ClaimPolicy::Expired => Some(now_ms),
        ClaimPolicy::TerminatedOwner | ClaimPolicy::Unclaimed => None,
    }
}

/// Rule — Only a claim by reason of death reads the termination of the holder.
#[cfg_attr(verus_keep_ghost, verus_spec(holder_read => ensures claim_termination_rule(policy, holder, holder_read)))]
pub fn claim_termination<'a>(policy: ClaimPolicy, holder: &'a str) -> Option<&'a str> {
    match policy {
        ClaimPolicy::TerminatedOwner => Some(holder),
        ClaimPolicy::Expired | ClaimPolicy::Unclaimed => None,
    }
}

/// Rule — A claim by reason of death goes on only with the termination that was read. Any other claim needs none.
#[cfg_attr(verus_keep_ghost, verus_spec(witnessed => ensures claim_death_rule(policy, ended, witnessed)))]
pub fn claim_death_witnessed<R>(policy: ClaimPolicy, ended: Option<R>) -> bool {
    match policy {
        ClaimPolicy::TerminatedOwner => ended.is_some(),
        ClaimPolicy::Expired | ClaimPolicy::Unclaimed => true,
    }
}

/// Rule — A claim whose transaction never started ends there, also after a transient failure. Any later result goes on like every phase write.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures claim_next_rule(result, next)))]
pub fn claim_next(result: PhaseResult) -> PhaseNext {
    match result {
        PhaseResult::StartFailed { .. } => PhaseNext::Refuse,
        _ => phase_next(result),
    }
}

/// Rule — A member without a name has no termination to read.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures named_member_rule(member, named)))]
pub fn named_member<'a>(member: &'a str) -> Option<&'a str> {
    if member.is_empty() {
        None
    } else {
        Some(member)
    }
}

/// How the claimed lease follows the held one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseClaim {
    Reacquire,
    TakeOver,
}

/// Rule — The holder reacquires its own lease. Another member takes it over.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures lease_claim_rule(holder, member, claim)))]
pub fn lease_claim(holder: &str, member: &str) -> LeaseClaim {
    if member == holder {
        LeaseClaim::Reacquire
    } else {
        LeaseClaim::TakeOver
    }
}

/// Rule — An operation without an owner epoch stays without one. The holder keeps its epoch. Another member starts above every reservation of the row.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed =>
    requires held_epoch != 0 && member@ != holder@ ==> after_reservations.requires((epoch,)) && one_result_of(after_reservations, epoch),
    ensures claimed_epoch_rule(held_epoch, holder, member, epoch, after_reservations, claimed)
))]
pub fn claimed_epoch<E>(
    held_epoch: u64,
    holder: &str,
    member: &str,
    epoch: u64,
    after_reservations: impl FnOnce(u64) -> Result<u64, E>,
) -> Result<u64, E> {
    if held_epoch == 0 {
        Ok(0)
    } else if member == holder {
        Ok(epoch)
    } else {
        after_reservations(epoch)
    }
}

/// The store wrote another fence than the one of the claimed lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct OtherFence;

/// Rule — A claim is confirmed only when the store wrote exactly the fence of its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_fence_rule(outcome, fence, successor, result)))]
pub fn claimed_fence<T>(
    outcome: PreemptionOutcome,
    fence: u64,
    successor: T,
) -> Result<Confirmed<T>, OtherFence> {
    match outcome {
        PreemptionOutcome::Applied { fence: written } => {
            if written == fence {
                Ok(Confirmed::Applied(successor))
            } else {
                Err(OtherFence)
            }
        }
        PreemptionOutcome::StaleFence => Ok(Confirmed::StaleFence),
        PreemptionOutcome::Superseded => Ok(Confirmed::Superseded),
    }
}

/// Rule — An executing lease is never renewed beyond its deadline, and a renewal must be longer than the held lease.
#[cfg_attr(verus_keep_ghost, verus_spec(until => ensures renewed_until_rule(phase, renewed_ms, held_ms, deadline_ms, until)))]
pub fn renewed_until(
    phase: OpExecPhase,
    renewed_ms: i64,
    held_ms: i64,
    deadline_ms: i64,
) -> Option<i64> {
    let until = match phase {
        OpExecPhase::Executing if deadline_ms < renewed_ms => deadline_ms,
        OpExecPhase::Executing | OpExecPhase::FencingRollback => renewed_ms,
    };
    if until <= held_ms {
        None
    } else {
        Some(until)
    }
}

/// Rule — A renewal is confirmed only by a stored operation that renews the complete expected one. A missing row confirms nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures confirmed_renewal_rule(stored, expected, confirmed)))]
pub fn confirmed_renewal(
    stored: Option<OperationContext>,
    expected: &OperationContext,
) -> Option<OperationContext> {
    match stored {
        Some(stored) => {
            if stored.renews_receiver_operation(expected) {
                Some(stored)
            } else {
                None
            }
        }
        None => None,
    }
}

/// Rule — Only a superseded renewal of an executing attempt is tried once more, in the rollback that began meanwhile.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures renewal_retry_rule(outcome, phase, retry)))]
pub fn renewal_retry_phase(outcome: &Confirmed<()>, phase: OpExecPhase) -> Option<OpExecPhase> {
    match (outcome, phase) {
        (Confirmed::Superseded, OpExecPhase::Executing) => Some(OpExecPhase::FencingRollback),
        _ => None,
    }
}

/// Rule — Only a Sandbox operation with a named holder gives up its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures lease_release_rule(resource, holder, admitted)))]
pub fn lease_release_admitted(resource: &OperationResource, holder: &str) -> bool {
    matches!(resource, OperationResource::Sandbox) && !holder.is_empty()
}

/// Rule — An executing attempt also releases a rollback that began meanwhile. A rollback releases only itself.
#[cfg_attr(verus_keep_ghost, verus_spec(phases => ensures released_phases_rule(phase, phases@)))]
pub fn released_phases(phase: OpExecPhase) -> Vec<OpExecPhase> {
    let mut phases = Vec::new();
    if matches!(phase, OpExecPhase::Executing) {
        phases.push(OpExecPhase::Executing);
    }
    phases.push(OpExecPhase::FencingRollback);
    phases
}

/// Rule — A lost credential dispatch rolls back only an executing Create. A predecessor's dispatch needs a claimed pool Sandbox and a later fence.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures lost_issuance_rule(lost, kind, phase, fence, origin, admitted)))]
pub fn lost_issuance_admitted(
    lost: LostIssuance,
    kind: MajorOpKind,
    phase: OpExecPhase,
    fence: u64,
    origin: u64,
) -> bool {
    let create = match lost {
        LostIssuance::Predecessor => {
            matches!(kind, MajorOpKind::ClaimPreparedSandbox) && fence > origin
        }
        LostIssuance::Settled => matches!(
            kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        ),
    };
    create && matches!(phase, OpExecPhase::Executing)
}
