//! Decisions following Restart admission and teardown observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_observation_rules_spec.rs");

// Rule — Retry a transient transaction-start error only while another attempt remains.
#[cfg_attr(verus_keep_ghost, verus_spec(retry =>
    ensures retry_start_rule(transient, attempt, limit, retry)
))]
pub fn retry_start(transient: bool, attempt: usize, limit: usize) -> bool {
    transient && attempt < limit
}

// Rule — Require the stored revision to be the next revision and no later than the current Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures teardown_revision_rule(expected, stored, current, valid)
))]
pub fn teardown_revision(expected: u64, stored: i64, current: u64) -> bool {
    if stored < 0 {
        return false;
    }
    let stored = stored as u64;
    expected.checked_add(1) == Some(stored) && stored <= current
}
