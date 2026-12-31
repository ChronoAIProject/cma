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
