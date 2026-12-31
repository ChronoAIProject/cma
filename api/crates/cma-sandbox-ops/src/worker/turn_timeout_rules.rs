//! Admission and outcome of a retained turn timeout attempt.

use crate::reconciliation_direct_attempt_rules::DirectStoreFailure;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_timeout_rules_spec.rs");

// Rule — Read the recorded command only from an armed policy with the discovered deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_candidate_rule(observed, deadline, result)))]
pub fn turn_timeout_candidate<T>(observed: Option<(&T, bool, i64)>, deadline: i64) -> Option<&T> {
    match observed {
        Some((policy, true, armed_deadline)) if armed_deadline == deadline => Some(policy),
        _ => None,
    }
}

// Rule — A short discovery page has no continuation. A page at the limit retains its cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_page_complete_rule(rows, limit, result)))]
pub fn turn_timeout_page_complete(rows: usize, limit: usize) -> bool {
    rows < limit
}

// Rule — Report elapsed time past the deadline in milliseconds, limited to the signed range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_overdue_ms_rule(now, deadline, result)))]
pub fn turn_timeout_overdue_ms(now: i64, deadline: i64) -> i64 {
    let elapsed = now as i128 - deadline as i128;
    if elapsed <= 0 {
        0
    } else if elapsed > i64::MAX as i128 {
        i64::MAX
    } else {
        elapsed as i64
    }
}

// Rule — A timed-out attempt reports its deadline, a Store conflict reports change, other failures report an unconfirmed terminal, and success adds no failure label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures turn_timeout_attempt_outcome_rule(completed, label)))]
pub fn turn_timeout_attempt_outcome(
    completed: Option<Result<(), DirectStoreFailure>>,
) -> Option<&'static str> {
    match completed {
        None => Some("attempt_deadline"),
        Some(Ok(())) => None,
        Some(Err(failure)) => {
            if matches!(failure, DirectStoreFailure::Conflict) {
                Some("changed")
            } else {
                Some("terminal_unconfirmed")
            }
        }
    }
}
