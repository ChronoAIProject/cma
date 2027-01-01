//! Parent readiness reporting and the original claim wait slice.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_parent_progress_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_READINESS_LIMIT_NS: u128 = 180_000_000_000;

/// Rule — Take the smaller of the original remaining parent time and the
/// maximum time held by one claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_wait_rule(remaining_ns, result)))]
pub fn lifecycle_claim_wait(remaining_ns: u128) -> u128 {
    remaining_ns.min(CLAIM_READINESS_LIMIT_NS)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParentProgress {
    pub sandbox: bool,
    pub credential: bool,
}

/// Rule — Report each original observation at most once. An Active Sandbox
/// also suffices for either outstanding notification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_parent_progress_rule(reported, status, runtime_observed, delivered, result)))]
pub fn lifecycle_parent_progress(
    reported: ParentProgress,
    status: SandboxStatus,
    runtime_observed: bool,
    delivered: bool,
) -> ParentProgress {
    let active = matches!(status, SandboxStatus::Active);
    ParentProgress {
        sandbox: !reported.sandbox && (runtime_observed || active),
        credential: !reported.credential && (delivered || active),
    }
}
