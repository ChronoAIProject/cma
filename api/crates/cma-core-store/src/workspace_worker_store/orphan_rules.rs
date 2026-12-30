//! Decisions for deferring Workspace work after a parent refusal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("orphan_rules_spec.rs");

/// Report the observed reason for deferral, or preserve work for a matching parent.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures orphan_reason_matches(owner, parent_owner, reason)))]
pub fn deferral_reason(owner: &str, parent_owner: Option<&str>) -> Option<&'static str> {
    match parent_owner {
        None => Some("missing_parent"),
        Some(parent) if parent != owner => Some("owner_mismatch"),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures orphan_revision_succeeds(revision, next)))]
pub fn deferral_revision(revision: i64) -> Option<i64> {
    revision.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures one_orphan_deferral(modified, applied)))]
pub fn deferral_was_applied(modified: u64) -> bool {
    modified == 1
}
