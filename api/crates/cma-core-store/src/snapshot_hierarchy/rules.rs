//! Decide how a hierarchy snapshot is opened, repeated and completed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one hierarchy read returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HierarchyTarget {
    Sandbox,
    Detail,
    Workspace,
}

/// Why one snapshot attempt did not return its value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptFailure {
    Refused,
    Driver { transient: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchRead {
    Empty,
    Invalid,
    Read,
}

// Rule — A snapshot session replaces the transaction only for a Sandbox and only when it is enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures snapshot_session_rule(enabled, target, used)))]
pub fn snapshot_session_is_used(enabled: bool, target: HierarchyTarget) -> bool {
    enabled && !matches!(target, HierarchyTarget::Workspace)
}

// Rule — Only a transient driver failure is repeated on a fresh session.
#[cfg_attr(verus_keep_ghost, verus_spec(repeated => ensures repeated_attempt_rule(failure, repeated)))]
pub fn attempt_is_repeated(failure: AttemptFailure) -> bool {
    match failure {
        AttemptFailure::Refused => false,
        AttemptFailure::Driver { transient } => transient,
    }
}

// Rule — An empty batch needs no session, and a batch above the page maximum is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures batch_read_rule(requested, maximum, read)))]
pub fn batch_read(requested: usize, maximum: usize) -> BatchRead {
    if requested == 0 {
        BatchRead::Empty
    } else if requested > maximum {
        BatchRead::Invalid
    } else {
        BatchRead::Read
    }
}

// Rule — The start of an active turn is looked up only when the Task evidence did not bring it.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures missing_start_rule(active_turn, known, missing)))]
pub fn active_start_is_missing(active_turn: Option<u64>, known: Option<&str>) -> bool {
    active_turn.is_some() && known.is_none()
}
