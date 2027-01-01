//! Who may claim the automatic title of an Agent and which Sandbox the claim is bound to.

use crate::agent_title_state::mutation::rules::{title_claim_millis, ClaimMode, Effect, Source};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The longest name of a claim holder in bytes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TITLE_HOLDER_BYTES: usize = 256;

// Rule — A claim names its holder. A blank name or one beyond the limit is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_holder_rule(blank, bytes, allowed)))]
pub fn title_holder_allowed(blank: bool, bytes: usize) -> bool {
    !blank && bytes <= TITLE_HOLDER_BYTES
}

// Rule — The database clock times a claim once provider effects are retained, or once this Agent retains one.
#[cfg_attr(verus_keep_ghost, verus_spec(server => ensures title_claim_clock_rule(custody, effect, server)))]
pub fn title_claim_server_time(custody: bool, effect: Effect<'_>) -> bool {
    custody || !matches!(effect, Effect::Legacy)
}

// Rule — A claim ends exactly its duration after its start. An end beyond the signed milliseconds is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures title_claim_end_rule(start, duration, end)))]
pub fn title_claim_end(start: i64, duration: u128) -> Option<i64> {
    match title_claim_millis(duration) {
        Some(duration) => start.checked_add(duration),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleAdmission {
    /// No claim is possible.
    Settled,
    /// A claim needs a complete turn in the Agent log.
    ReadTranscript,
    /// The retained result is published without another request.
    Admitted,
}

// Rule — Only an Agent that is not deleted and has no title, or only its fallback, may be claimed. An effect without a known result is never sent again and keeps a stored fallback. Only an accepted result needs no transcript.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures title_admission_rule(status, stored, effect, admission)))]
pub fn title_admission(
    status: AgentStatus,
    stored: Option<Source>,
    effect: Effect<'_>,
) -> TitleAdmission {
    let replaceable = match stored {
        None => true,
        Some(Source::Fallback) => !matches!(effect, Effect::Unresolved),
        Some(Source::Generated | Source::User) => false,
    };
    if matches!(status, AgentStatus::Deleted) || !replaceable {
        TitleAdmission::Settled
    } else if matches!(effect, Effect::Accepted(_)) {
        TitleAdmission::Admitted
    } else {
        TitleAdmission::ReadTranscript
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleLeaseHold {
    Free,
    SameRequest,
    OtherRequest,
}

// Rule — A lease holds until its end. While it holds, only the same request receives it again.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures title_lease_hold_rule(expires, same_request, now, hold)))]
pub fn title_lease_hold(expires: i64, same_request: bool, now: i64) -> TitleLeaseHold {
    if expires <= now {
        TitleLeaseHold::Free
    } else if same_request {
        TitleLeaseHold::SameRequest
    } else {
        TitleLeaseHold::OtherRequest
    }
}

/// What a new claim may do and which attempt it is.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleClaimPlan {
    pub mode: ClaimMode,
    pub attempts: u32,
}

// Rule — An accepted result is claimed at once and counts no attempt. Any other claim waits for its retry time. After the last attempt, or with an effect without a known result, the claim allows only the fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures title_claim_plan_rule(effect, due, attempts, maximum, plan)))]
pub fn title_claim_plan(
    effect: Effect<'_>,
    due: bool,
    attempts: u32,
    maximum: u32,
) -> Option<TitleClaimPlan> {
    if matches!(effect, Effect::Accepted(_)) {
        return Some(TitleClaimPlan {
            mode: ClaimMode::Generate,
            attempts,
        });
    }
    if !due {
        return None;
    }
    if matches!(effect, Effect::Unresolved) || attempts >= maximum {
        return Some(TitleClaimPlan {
            mode: ClaimMode::FallbackOnly,
            attempts,
        });
    }
    Some(TitleClaimPlan {
        mode: ClaimMode::Generate,
        attempts: attempts + 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleCustodyStart {
    Unchanged,
    Ready,
    Unresolved,
}

// Rule — The first claim with custody starts to retain effects. An earlier attempt kept no evidence of its request, so it starts without a known result.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures title_custody_start_rule(custody, effect, attempted, start)))]
pub fn title_custody_start(
    custody: bool,
    effect: Effect<'_>,
    attempted: bool,
) -> TitleCustodyStart {
    if !custody || !matches!(effect, Effect::Legacy) {
        TitleCustodyStart::Unchanged
    } else if attempted {
        TitleCustodyStart::Unresolved
    } else {
        TitleCustodyStart::Ready
    }
}

/// The Agent of a claim and the Sandbox that it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleParentFacts<'a> {
    pub agent_status: AgentStatus,
    pub agent_sandbox: &'a str,
    pub agent_owner: &'a str,
    pub agent_generation: Option<u64>,
    pub parent: &'a str,
    pub parent_owner: &'a str,
    pub parent_status: SandboxStatus,
    pub parent_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleParentage {
    Refused,
    Corrupt,
    Bound {
        agent_generation: i64,
        parent_generation: i64,
    },
}

// Rule — A claim of an Agent that is not deleted is bound to its active Sandbox with the same owner and to both running generations. A generation beyond the signed range is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(parentage => ensures title_parentage_rule(facts, parentage)))]
pub fn title_parentage(facts: TitleParentFacts<'_>) -> TitleParentage {
    if matches!(facts.agent_status, AgentStatus::Deleted)
        || !matches!(facts.parent_status, SandboxStatus::Active)
        || facts.parent != facts.agent_sandbox
        || facts.parent_owner != facts.agent_owner
    {
        return TitleParentage::Refused;
    }
    match (facts.agent_generation, facts.parent_generation) {
        (Some(agent), Some(parent)) if agent > 0 && parent > 0 => {
            if agent > i64::MAX as u64 || parent > i64::MAX as u64 {
                TitleParentage::Corrupt
            } else {
                TitleParentage::Bound {
                    agent_generation: agent as i64,
                    parent_generation: parent as i64,
                }
            }
        }
        _ => TitleParentage::Refused,
    }
}

/// The stored operation fence of a Sandbox row by its type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredParentFence {
    NoLease,
    Int32(i32),
    Int64(i64),
    Malformed,
}

// Rule — A Sandbox without an operation has no fence. The fence of an operation is a positive integer.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures title_parent_fence_rule(fence, valid)))]
pub fn title_parent_fence_valid(fence: StoredParentFence) -> bool {
    match fence {
        StoredParentFence::NoLease => true,
        StoredParentFence::Int32(fence) => fence > 0,
        StoredParentFence::Int64(fence) => fence > 0,
        StoredParentFence::Malformed => false,
    }
}

// Rule — A write searches the exact stored coordinate. One beyond the signed range is searched as the lowest value, which no row stores.
#[cfg_attr(verus_keep_ghost, verus_spec(searched => ensures title_filter_coordinate_rule(value, searched)))]
pub fn title_filter_coordinate(value: u64) -> i64 {
    if value <= i64::MAX as u64 {
        value as i64
    } else {
        i64::MIN
    }
}

// Rule — After an unknown commit the claim stands only when its exact lease is stored and its transcript is still there.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures title_claim_confirmed_rule(held, transcript, confirmed)))]
pub fn title_claim_confirmed(held: bool, transcript: Option<bool>) -> bool {
    held && matches!(transcript, Some(true))
}
