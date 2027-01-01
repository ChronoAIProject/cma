//! Eligibility of advisory holds before the durable rollback deadline.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_hold_work_rules_spec.rs");

// Rule — A hold may delay otherwise eligible work only with a known clock before its durable rollback deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_hold_before_rollback_rule(eligible, now, deadline, result)))]
pub fn startup_hold_before_rollback(
    eligible: bool,
    now: Option<i64>,
    deadline: Option<i64>,
) -> bool {
    match (now, deadline) {
        (Some(now), Some(deadline)) => eligible && now < deadline,
        _ => false,
    }
}
