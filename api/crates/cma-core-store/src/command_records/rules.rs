#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADMITTED: &str = "admitted";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PENDING_STARTUP: &str = "pending_startup";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INTERRUPTED: &str = "interrupted";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNNING: &str = "running";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_RUNNING: &str = "in_progress";
pub const WAITING_ACTION: &str = "waiting_action";

// Rule — Outer and nested statuses agree before mapping to the historical wire representation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_status_rule(outer, nested, result)))]
pub fn stored_status<'a>(outer: &'a str, nested: Option<&str>) -> Option<&'a str> {
    let nested = nested?;
    if nested != outer {
        return None;
    }
    let status = if outer == ADMITTED || outer == PENDING_STARTUP {
        "queued"
    } else if outer == RUNNING {
        LEGACY_RUNNING
    } else if outer == INTERRUPTED {
        "cancelled"
    } else {
        outer
    };
    Some(status)
}

// Rule — An interrupted stored command needs a live fence, original cursor and valid time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == interruption_rule(fence, cursor, admitted_cursor, time_valid, has_failure)))]
pub fn valid_interruption(
    fence: Option<i64>,
    cursor: Option<i64>,
    admitted_cursor: u64,
    time_valid: bool,
    has_failure: bool,
) -> bool {
    matches!(fence, Some(fence) if fence >= 1)
        && matches!(cursor, Some(cursor) if cursor >= 0 && cursor as u64 >= admitted_cursor)
        && time_valid
        && !has_failure
}

// Rule — Require strict queued-input decoding until a command dispatches or reaches a terminal state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == guard_input_rule(has_input, terminal, dispatched)))]
pub fn guard_input(has_input: bool, terminal: bool, dispatched: bool) -> bool {
    has_input && !terminal && !dispatched
}

// Rule — A compatible failure sidecar is valid only for an undispatched, legacy failed command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == failure_sidecar_rule(failed, dispatched, legacy_failure, sidecar_tag_matches)))]
pub fn valid_failure_sidecar(
    failed: bool,
    dispatched: bool,
    legacy_failure: bool,
    sidecar_tag_matches: bool,
) -> bool {
    failed && !dispatched && legacy_failure && sidecar_tag_matches
}
