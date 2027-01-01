//! Decide how a retirement is admitted, replayed and fenced.

use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::operation_claims::rules::{FoldedClaimDecision, FoldedClaimOutcome};

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What answers a retirement before its admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimGate<F, C> {
    /// The account of the owner is being deleted.
    Erasing,
    /// The operation claim has a stored row.
    Stored(F, C),
    /// Nothing. The admission decides.
    Open,
}

/// Rule — Under an operation claim, an account that is being deleted refuses first, and the stored row of the claim answers next. Without a claim neither is asked.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures claim_gate_rule(claim, erasing, stored, gate)))]
pub fn claim_gate<F, C>(claim: Option<F>, erasing: bool, stored: Option<C>) -> ClaimGate<F, C> {
    let claim = match claim {
        Some(claim) => claim,
        None => return ClaimGate::Open,
    };
    if erasing {
        return ClaimGate::Erasing;
    }
    match stored {
        Some(stored) => ClaimGate::Stored(claim, stored),
        None => ClaimGate::Open,
    }
}

/// Rule — A stored answer is replayed as it is. A claim of a different request and a claim that cannot answer keep their own names.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures stored_claim_answer_rule(decision, answer)))]
pub fn stored_claim_answer<O>(decision: FoldedClaimDecision<Vec<u8>>) -> FoldedClaimOutcome<O> {
    match decision {
        FoldedClaimDecision::Replay(stored) => FoldedClaimOutcome::Replayed(stored),
        FoldedClaimDecision::FingerprintMismatch => FoldedClaimOutcome::FingerprintMismatch,
        FoldedClaimDecision::Fallback => FoldedClaimOutcome::Fallback,
    }
}

/// Rule — A caller that keeps a retained change is refused while such a change is admitted, and when the revision cannot advance.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures retained_change_refuses_rule(keep, revision, admitted, refused)))]
pub fn retained_change_refuses<T>(keep: bool, revision: u64, admitted: Option<T>) -> bool {
    keep && (revision == u64::MAX || admitted.is_some())
}

/// Whether a repeated request still holds its retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayHold {
    CheckFence,
    Held,
    Conflict,
}

/// Rule — Only the lease of a retirement can be replayed, and only while the stored row still has its fence. The fence is not read for another kind of lease.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures replay_hold_rule(kind, fence, hold)))]
pub fn replay_hold(kind: MajorOpKind, fence: Option<FenceCheck>) -> ReplayHold {
    if !matches!(kind, MajorOpKind::RetireSandbox) {
        return ReplayHold::Conflict;
    }
    match fence {
        None => ReplayHold::CheckFence,
        Some(FenceCheck::Current) => ReplayHold::Held,
        Some(FenceCheck::StaleFence | FenceCheck::Superseded) => ReplayHold::Conflict,
    }
}

/// What a repeated request gets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayAnswer {
    /// An operator admitted this retirement, but its children are not sealed yet.
    CompleteAdmission,
    Accepted,
    Retired,
}

/// Rule — A retiring Sandbox without a seal has its older admission completed. A retired one answers with its deadline, and every other one with its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures replay_answer_rule(status, sealed, answer)))]
pub fn replay_answer(status: SandboxStatus, sealed: bool) -> ReplayAnswer {
    match status {
        SandboxStatus::Retired => ReplayAnswer::Retired,
        SandboxStatus::Retiring if !sealed => ReplayAnswer::CompleteAdmission,
        _ => ReplayAnswer::Accepted,
    }
}

/// Rule — The replaced lease is recorded only when older debts have moved the fence of this retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(predecessor => ensures replaced_predecessor_rule(lease, admitted, held, predecessor)))]
pub fn replaced_predecessor<L>(lease: Option<L>, admitted: u64, held: u64) -> Option<L> {
    if held == admitted {
        return None;
    }
    lease
}

/// How the parent takes the lease of its retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SealFence {
    /// The parent write waits for the seal, on a row that still has this fence.
    WithSeal {
        stored: Option<u64>,
    },
    /// The parent is written before its children, on a row that has this fence now.
    BeforeChildren {
        stored: Option<u64>,
    },
    Conflict,
    Overflow,
}

/// Rule — A fence that has not moved is the next one after the stored lease, and its write waits for the seal. A fence that older debts have moved is written now, over the one just before it.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures seal_fence_rule(admitted, held, stored, fence)))]
pub fn seal_fence(admitted: u64, held: u64, stored: Option<u64>) -> SealFence {
    if held != admitted {
        return SealFence::BeforeChildren {
            stored: held.checked_sub(1),
        };
    }
    let last = match stored {
        Some(fence) => fence,
        None => 0,
    };
    match last.checked_add(1) {
        None => SealFence::Overflow,
        Some(next) if next == held => SealFence::WithSeal { stored },
        Some(_) => SealFence::Conflict,
    }
}

/// Rule — The parent is written only when the store has given it the fence of this lease.
#[cfg_attr(verus_keep_ghost, verus_spec(written => ensures moved_fence_is_written_rule(outcome, held, written)))]
pub fn moved_fence_is_written(outcome: PreemptionOutcome, held: u64) -> bool {
    match outcome {
        PreemptionOutcome::Applied { fence } => fence == held,
        PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => false,
    }
}
