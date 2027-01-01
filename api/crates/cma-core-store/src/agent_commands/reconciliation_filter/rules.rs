//! Conditions of the MongoDB expressions that find active reconciliation markers.

use super::super::reconciliation_reason::Reason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STOP_RESPONSE_FAILURE_CHECKED: &str = "stop_response_failure_checked";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STOP_RESPONSE_RECHECK: &str = "stop_response_recheck_reason";

/// Operators, marker fields and compared values of the active marker expression.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActiveMarker {
    pub every: &'static str,
    pub either: &'static str,
    pub equal: &'static str,
    pub later: &'static str,
    pub type_of: &'static str,
    pub fallback: &'static str,
    pub version: (&'static str, i32),
    pub revision: (&'static str, &'static str),
    pub sequence: (&'static str, &'static str),
    pub parked: (&'static str, bool),
    pub retry: (&'static str, &'static str),
}

// Rule — An active marker has version one and the revision and dispatch of its row, and is parked or waits for a later time.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures active_marker_query_rule(marker)))]
pub fn active_marker() -> ActiveMarker {
    ActiveMarker {
        every: "$and",
        either: "$or",
        equal: "$eq",
        later: "$gt",
        type_of: "$type",
        fallback: "$ifNull",
        version: ("version", 1),
        revision: ("command_revision", "$revision"),
        sequence: ("operation_sequence", "missing"),
        parked: ("parked", true),
        retry: ("retry_after", "$$NOW"),
    }
}

/// Operators, marker fields and compared values of the park that discovery reads again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UncheckedPark {
    pub every: &'static str,
    pub either: &'static str,
    pub negate: &'static str,
    pub equal: &'static str,
    pub different: &'static str,
    pub member: &'static str,
    pub fallback: &'static str,
    pub parked: (&'static str, bool),
    pub reason: &'static str,
    pub reasons: [&'static str; 3],
    pub checked: (&'static str, bool),
    pub recheck: &'static str,
}

// Rule — Discovery reads a permanent target-loss park again until its failed writes are checked for the same reason.
#[cfg_attr(verus_keep_ghost, verus_spec(park => ensures unchecked_park_query_rule(park)))]
pub fn unchecked_park() -> UncheckedPark {
    UncheckedPark {
        every: "$and",
        either: "$or",
        negate: "$not",
        equal: "$eq",
        different: "$ne",
        member: "$in",
        fallback: "$ifNull",
        parked: ("parked", true),
        reason: "reason",
        reasons: [
            Reason::StopResponseRuntimeReplaced.code(),
            Reason::StopResponseTurnChanged.code(),
            Reason::StopResponseSourceSettled.code(),
        ],
        checked: (STOP_RESPONSE_FAILURE_CHECKED, true),
        recheck: STOP_RESPONSE_RECHECK,
    }
}
