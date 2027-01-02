//! Cold target owner selection and post-commit wake decisions.

use crate::warm_pool::WarmPoolStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_provision_spec.rs");

/// Preserve the router's supplied owner or use the requesting member when there is no owner.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_provision_owner_rule(owner, fallback, r)))]
pub fn cold_provision_owner(owner: Option<String>, fallback: &str) -> String {
    match owner {
        Some(owner) => owner,
        None => fallback.to_owned(),
    }
}

/// An already Active cold target needs no wake from this commit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_target_wake_rule(status, r)))]
pub fn cold_target_needs_wake(status: WarmPoolStatus) -> bool {
    !matches!(status, WarmPoolStatus::Active)
}
