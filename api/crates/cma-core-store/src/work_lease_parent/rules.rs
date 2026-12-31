//! Qualify the decoded Sandbox parent for ordinary Workspace lease renewal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_renewal_rule(parent_owner, claimed_owner, retirement_pending, capture_pending, rotating, lifecycle_deferred, result)))]
pub fn parent_renewal_allowed(
    parent_owner: &str,
    claimed_owner: &str,
    retirement_pending: bool,
    capture_pending: bool,
    rotating: bool,
    lifecycle_deferred: bool,
) -> bool {
    !(parent_owner != claimed_owner
        || retirement_pending
        || capture_pending
        || rotating
        || lifecycle_deferred)
}

/// One stored fence that a writer may advance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceTerm {
    Missing,
    LongBelow(i64),
}

/// The row passes when its fence meets one of the terms. The write then adds `step`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FenceStep {
    pub accepted: [FenceTerm; 2],
    pub step: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_step_rule(result)))]
pub fn next_fence_step() -> FenceStep {
    FenceStep {
        accepted: [FenceTerm::Missing, FenceTerm::LongBelow(i64::MAX)],
        step: 1,
    }
}
