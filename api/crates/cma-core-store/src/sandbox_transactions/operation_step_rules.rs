//! Decide each step of a claim, a renewal and a release of one held Sandbox operation.
use super::operation_claim_rules::{claim_cutoff, named_member, renewed_until, ClaimPolicy};
use crate::operation_rules::displaced_lease_rules::{held_lease, HeldLease};
use cma_sandbox_domain::{lease::LeaseObservation, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operation_step_rules_spec.rs");

/// The stored fields that prove the end of a member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberEnd<'a> {
    pub member: &'a str,
    /// This field must hold a text that is not empty.
    pub ended_by: &'static str,
    pub text_type: &'static str,
    /// The server must have reached this time.
    pub expired: &'static str,
}

// Rule — A member has ended only when its row names what ended it and its time has run out at the server. Nobody has no end.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures member_end_rule(member, end)))]
pub fn member_end(member: &str) -> Option<MemberEnd<'_>> {
    match named_member(member) {
        None => None,
        Some(member) => Some(MemberEnd {
            member,
            ended_by: "terminated_by_incarnation",
            text_type: "string",
            expired: "expires_at",
        }),
    }
}

/// The lease of its own holder, as it was read, and what a renewal has done so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RenewalFacts {
    pub phase: OpExecPhase,
    pub held_ms: i64,
    pub deadline_ms: i64,
    /// The end that the lease can have from now on. A lease that has ended has none.
    pub renewed_ms: Option<Option<i64>>,
    pub written: Option<bool>,
}

/// The next step of a renewal by the holder of the lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalStep {
    /// Renew the lease at the time of the server.
    ReadTime,
    /// The lease has ended or is no longer stored.
    Mismatch,
    /// The lease already ends at its deadline.
    AtDeadline,
    Write(i64),
    /// Read the operation back with this end.
    ReadBack(i64),
}

// Rule — A holder renews only a live lease, never beyond the deadline of a running operation, and only a later end is written. A lease is renewed only when its operation is read back after exactly one write.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures owned_renewal_step_rule(facts, step)))]
pub fn renewal_step(facts: &RenewalFacts) -> RenewalStep {
    let renewed_ms = match facts.renewed_ms {
        None => return RenewalStep::ReadTime,
        Some(None) => return RenewalStep::Mismatch,
        Some(Some(renewed_ms)) => renewed_ms,
    };
    let until = renewed_until(facts.phase, renewed_ms, facts.held_ms, facts.deadline_ms);
    let Some(until) = until else {
        return RenewalStep::AtDeadline;
    };
    match facts.written {
        None => RenewalStep::Write(until),
        Some(false) => RenewalStep::Mismatch,
        Some(true) => RenewalStep::ReadBack(until),
    }
}

/// The next step after a lost dispatch of a credential.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostDispatchStep<K, U> {
    Superseded,
    /// Write the marker of the rollback.
    Write,
    /// The write has its answer.
    Answer(K),
    /// The commit had no answer: read the same marker back.
    ReadBack(U),
}

// Rule — Only an admitted loss writes a marker. A commit without an answer counts only when its own marker is read back.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures lost_dispatch_step_rule(admitted, written, step)))]
pub fn lost_dispatch_step<K, U>(
    admitted: bool,
    written: Option<Result<K, U>>,
) -> LostDispatchStep<K, U> {
    if !admitted {
        return LostDispatchStep::Superseded;
    }
    match written {
        None => LostDispatchStep::Write,
        Some(Ok(known)) => LostDispatchStep::Answer(known),
        Some(Err(unknown)) => LostDispatchStep::ReadBack(unknown),
    }
}

/// How often a claim is tried while its transactions abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_ATTEMPTS: usize = 5;

/// The next step of a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimRun<E> {
    Superseded,
    InvalidCustody,
    /// Try the claim in a transaction of its own, a repeated one after other tasks.
    Attempt {
        repeated: bool,
    },
    GiveUp(E),
}

// Rule — A claim is refused by its policy before its custody is judged. An aborted transaction is repeated until the fifth one, and then its last error is the answer.
#[cfg_attr(verus_keep_ghost, verus_spec(run => ensures claim_run_rule(policy_admits, custody_admitted, attempts, aborted, run)))]
pub fn claim_run<E>(
    policy_admits: bool,
    custody_admitted: bool,
    attempts: usize,
    aborted: Option<E>,
) -> ClaimRun<E> {
    if !policy_admits {
        return ClaimRun::Superseded;
    }
    if !custody_admitted {
        return ClaimRun::InvalidCustody;
    }
    match aborted {
        Some(error) if attempts >= CLAIM_ATTEMPTS => ClaimRun::GiveUp(error),
        _ => ClaimRun::Attempt {
            repeated: attempts > 0,
        },
    }
}

/// The stored lease of a Sandbox that a release ends.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct HeldSandboxLease<'a> {
    pub shard: u16,
    pub status: &'a str,
    pub lease: HeldLease<'a>,
}

// Rule — A release ends only the live lease of this operation on a Sandbox that still has the same shard and status.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_sandbox_lease_rule(sandbox, shard, status, lease, fence, held)))]
pub fn held_sandbox_lease<'a>(
    sandbox: &'a str,
    shard: u16,
    status: &'a str,
    lease: &LeaseObservation<'a>,
    fence: i64,
) -> HeldSandboxLease<'a> {
    HeldSandboxLease {
        shard,
        status,
        lease: held_lease(sandbox, lease, fence),
    }
}

/// What the stored lease and the stored pause before a retry must be for a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaimableLease {
    pub until_ms: i64,
    /// A lease that had to end must end at this time at the latest.
    pub ended_by_ms: Option<i64>,
    /// This field is absent, null, or not later than the time beside it.
    pub retry_at: &'static str,
    pub retry_by_ms: i64,
}

// Rule — A claim takes the lease that was read. A claim of an ended lease also needs its end, and every claim waits for the pause before the next retry.
#[cfg_attr(verus_keep_ghost, verus_spec(claimable => ensures claimable_lease_rule(policy, lease_until_ms, now_ms, claimable)))]
pub fn claimable_lease(policy: ClaimPolicy, lease_until_ms: i64, now_ms: i64) -> ClaimableLease {
    ClaimableLease {
        until_ms: lease_until_ms,
        ended_by_ms: claim_cutoff(policy, now_ms),
        retry_at: "op_retry_at_ms",
        retry_by_ms: now_ms,
    }
}

/// Why a claimed operation has no successor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSuccessor<E> {
    /// The lease cannot advance.
    Lease,
    Epoch(E),
}

// Rule — A claimed operation goes on only with an advanced lease and an epoch. A lease that cannot advance is refused before the epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures claim_successor_rule(lease, epoch, parts)))]
pub fn claim_successor<L, E>(
    lease: Option<L>,
    epoch: Result<u64, E>,
) -> Result<(L, u64), NoSuccessor<E>> {
    match (lease, epoch) {
        (None, _) => Err(NoSuccessor::Lease),
        (Some(_), Err(error)) => Err(NoSuccessor::Epoch(error)),
        (Some(lease), Ok(epoch)) => Ok((lease, epoch)),
    }
}

// Rule — A Pause takes over a result only when it names one and the update stored the same. A result that is missing on both sides is not the same one.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures handed_result_rule(named, same, kept)))]
pub fn handed_result(named: bool, same: bool) -> bool {
    named && same
}
