#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_work_lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIM_SECONDS: u64 = 70;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_work_state_rule(retained_view, result)
))]
pub fn report_work_state(retained_view: bool) -> &'static str {
    if retained_view {
        "view_running"
    } else {
        "running"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PressureRetry {
    pub started_within: u64,
    pub minimum_remaining: u64,
    pub wait_seconds: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_pressure_retry_rule(generation, result)
))]
pub fn report_pressure_retry(generation: i64) -> Option<PressureRetry> {
    if generation != 1 {
        return None;
    }
    Some(PressureRetry {
        started_within: 30,
        minimum_remaining: CLAIM_SECONDS,
        wait_seconds: 5,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_pressure_created_at_rule(sample, age, result)
))]
pub fn report_pressure_created_at(sample: u64, age: u64) -> u64 {
    sample.saturating_sub(age)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_work_deadline_rule(sample, delay, result)
))]
pub fn report_work_deadline(sample: u64, delay: u64) -> Option<i64> {
    Some(sample.checked_add(delay)? as i64)
}
