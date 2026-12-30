//! Admission and refresh decisions for a late Revive receiver.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_acquisition_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviveGrantAction {
    Refuse,
    Refresh { operation: bool, placement: bool },
    Admit,
}

/// Rule — Refresh only the short renewable authorities of a live claim, then require strict receiver coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    revive_late_grant(hard_ms, operation_ms, placement_ms, receiver_ms, target_ms, may_refresh, result)
))]
pub fn plan_late_revive_grant(
    hard_ms: i64,
    operation_ms: i64,
    placement_ms: i64,
    receiver_ms: i64,
    target_ms: i64,
    may_refresh: bool,
) -> ReviveGrantAction {
    if hard_ms <= receiver_ms || operation_ms <= 0 || placement_ms <= 0 {
        return ReviveGrantAction::Refuse;
    }
    let operation = operation_ms < target_ms;
    let placement = placement_ms < target_ms;
    if may_refresh && (operation || placement) {
        return ReviveGrantAction::Refresh {
            operation,
            placement,
        };
    }
    if operation_ms > receiver_ms && placement_ms > receiver_ms {
        ReviveGrantAction::Admit
    } else {
        ReviveGrantAction::Refuse
    }
}

/// Rule — Only an executing Revive for the claimed Sandbox can enter late grant acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_acquisition_rule(is_revive, is_executing, claimed, candidate)
))]
pub fn admits_late_revive_acquisition(
    is_revive: bool,
    is_executing: bool,
    claimed: &str,
    candidate: &str,
) -> bool {
    is_revive && is_executing && claimed == candidate
}
