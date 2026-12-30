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
