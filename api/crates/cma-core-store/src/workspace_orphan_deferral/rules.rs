//! Classify the observed Workspace parent and bound the deferral revision.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrphanParent {
    Missing,
    ForeignOwner,
    Present,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_parent_rule(owner, observed_owner, result)))]
pub fn orphan_parent(owner: &str, observed_owner: Option<&str>) -> OrphanParent {
    match observed_owner {
        None => OrphanParent::Missing,
        Some(observed) if observed == owner => OrphanParent::Present,
        Some(_) => OrphanParent::ForeignOwner,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_revision_rule(revision, result)))]
pub fn orphan_next_revision(revision: i64) -> Option<i64> {
    if revision == i64::MAX {
        None
    } else {
        Some(revision + 1)
    }
}
