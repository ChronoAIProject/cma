//! Decisions for a renewed ordinary-work lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_lease_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_LEASE_SECONDS: u64 = 15;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_RENEW_SECONDS: u64 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// Resolve a timed parent or renewal read using the caller's exact refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(resolved =>
    ensures work_lease_read_rule(observed, timed_out, missing, resolved),
))]
pub fn resolve_work_lease_read<T, E>(
    observed: Option<Result<Option<T>, E>>,
    timed_out: E,
    missing: E,
) -> Result<T, E> {
    match observed {
        None => Err(timed_out),
        Some(Err(error)) => Err(error),
        Some(Ok(None)) => Err(missing),
        Some(Ok(Some(value))) => Ok(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkParentIdentity<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
}

/// Only a claimed Workspace can bind its existing Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    ensures work_parent_binding_rule(workspace_parent, observed, bound),
))]
pub fn work_parent_matches(
    workspace_parent: Option<WorkParentIdentity<'_>>,
    observed: WorkParentIdentity<'_>,
) -> bool {
    match workspace_parent {
        Some(parent) => parent.sandbox_id == observed.sandbox_id && parent.owner == observed.owner,
        None => false,
    }
}

/// A scope with a remaining lease is live until it closes.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures work_deadline_live_rule(closed, remaining_ns, live),
))]
pub fn work_deadline_is_live(closed: bool, remaining_ns: u128) -> bool {
    !closed && remaining_ns > 0
}

/// Qualify the grant against its original request-start deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures work_lease_grant_rule(granted_ns, remaining_ns, accepted),
))]
pub fn work_lease_grant_accepted(granted_ns: u128, remaining_ns: u128) -> bool {
    granted_ns <= WORK_LEASE_SECONDS as u128 * NANOS_PER_SECOND && remaining_ns > 0
}

/// Pick the request window only when it expires earlier than the current grant.
#[cfg_attr(verus_keep_ghost, verus_spec(request_window =>
    ensures work_renewal_cutoff_rule(current_remaining_ns, request_window),
))]
pub fn work_renewal_uses_request_window(current_remaining_ns: u128) -> bool {
    current_remaining_ns > WORK_RENEW_SECONDS as u128 * NANOS_PER_SECOND
}
