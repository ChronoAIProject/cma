#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Candidate {
    Skip { message_held: bool },
    Check { message_held: bool },
}

// Rule — A stale row cannot hold later messages. A current hold blocks messages but leaves other kinds eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_candidate_rule(held, stale, row_holds, message, result)))]
pub fn candidate(held: bool, stale: bool, row_holds: bool, message: bool) -> Candidate {
    if stale {
        return Candidate::Skip { message_held: held };
    }
    let message_held = held || row_holds;
    if message && message_held {
        Candidate::Skip { message_held }
    } else {
        Candidate::Check { message_held }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Parent {
    Current,
    ReadPresence,
}

// Rule — A confirmed parent write is sufficient. A missed write must check whether the row still exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_parent_fence_rule(matched, result)))]
pub fn parent_fence(matched: bool) -> Parent {
    if matched {
        Parent::Current
    } else {
        Parent::ReadPresence
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedCommand<'a> {
    pub id: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SelectedCommand<'a> {
    pub id: &'a str,
    pub revision: u64,
}

// Rule — An observed claim can acquire only the same command at the same revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_worker_claim_rule(observed, selected, result)))]
pub fn observed_claim(
    observed: Option<ObservedCommand<'_>>,
    selected: SelectedCommand<'_>,
) -> bool {
    match observed {
        None => true,
        Some(observed) => observed.id == selected.id && observed.revision == selected.revision,
    }
}

// Rule — Only the exact unexpired interrupt may invoke the lane claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_worker_claim_rule(same, interrupt, expired, result)))]
pub fn interrupt_claim(same: bool, interrupt: bool, expired: bool) -> bool {
    same && interrupt && !expired
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InterruptWrites {
    Conflict,
    MissingAudit,
    Applied,
}

// Rule — Both guarded updates must match before a missing audit counts as corruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_worker_writes_rule(command, lane, audit, result)))]
pub fn interrupt_writes(command: Option<u64>, lane: Option<u64>, audit: bool) -> InterruptWrites {
    if command != Some(1) || lane != Some(1) {
        InterruptWrites::Conflict
    } else if !audit {
        InterruptWrites::MissingAudit
    } else {
        InterruptWrites::Applied
    }
}
