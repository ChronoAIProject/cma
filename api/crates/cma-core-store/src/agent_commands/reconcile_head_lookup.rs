//! Admission for a reconciliation lookup of Agent heads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reconcile_head_lookup_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeadLookup {
    Reject,
    Empty,
    Read,
}

// Rule — A nonempty list at or below the cap can be read. An empty list needs no read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_head_lookup_rule(count, maximum, result)))]
pub fn reconcile_head_lookup(count: usize, maximum: usize) -> HeadLookup {
    if count > maximum {
        HeadLookup::Reject
    } else if count == 0 {
        HeadLookup::Empty
    } else {
        HeadLookup::Read
    }
}
