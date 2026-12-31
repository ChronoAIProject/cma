//! Decide who starts the revival of a command and what proves that it was stored.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("command_revival_rules_spec.rs");

/// Rule — Only a paused Sandbox of a routed deployment needs a member for its revival. Every other revival starts no operation of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures revival_member_rule(status, routed, needed)))]
pub fn revival_needs_member(status: SandboxStatus, routed: bool) -> bool {
    matches!(status, SandboxStatus::Paused) && routed
}

/// Rule — A transaction with the proof of a command is committed only while that proof is current. A transaction without one needs none.
/// `observed` is the one late look at the proof. The same proof can be current now and expired later.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures revival_proof_rule(observed, holds)))]
pub fn revival_proof_holds<T, E>(observed: Option<Result<T, E>>) -> bool {
    match observed {
        None | Some(Ok(_)) => true,
        Some(Err(_)) => false,
    }
}

/// Rule — A revival leaves its receipt on exactly one command, and only when that write changed it.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures revival_receipt_rule(matched, modified, left)))]
pub fn revival_receipt_is_left(matched: u64, modified: u64) -> bool {
    matched == 1 && modified == 1
}

/// Rule — An uncertain revival is confirmed only by its own receipt. A save without a command has no receipt to look for.
/// `found` tells whether the stored command holds the receipt of this save.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures revival_confirmed_rule(found, confirmed)))]
pub fn revival_is_confirmed(found: Option<bool>) -> bool {
    match found {
        Some(found) => found,
        None => true,
    }
}
