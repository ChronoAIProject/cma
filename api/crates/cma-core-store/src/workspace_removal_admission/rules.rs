//! Initial and replacement Workspace removal custody.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalPredecessor {
    Current,
    Discarded,
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures removal_predecessor_rule(current, discarded, source)))]
pub fn removal_predecessor(current: bool, discarded: bool) -> RemovalPredecessor {
    if current {
        RemovalPredecessor::Current
    } else if discarded {
        RemovalPredecessor::Discarded
    } else {
        RemovalPredecessor::Missing
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures removal_admission_rule(fence, observed, confirmed)))]
pub fn removal_admitted(fence: u64, observed: Option<u64>) -> bool {
    match observed {
        Some(written) => written == fence,
        None => false,
    }
}
