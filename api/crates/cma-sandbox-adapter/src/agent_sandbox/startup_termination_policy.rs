//! Match native startup observations to their retained container and Pod.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_termination_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupFailureRoute {
    OutOfMemory,
    Terminated,
    ExitedBeforeServing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_owned_pod_rule(name, uid, expected_name, expected_uid, result)))]
pub fn startup_owned_pod_identity(
    name: &str,
    uid: Option<&str>,
    expected_name: &str,
    expected_uid: &str,
) -> bool {
    name == expected_name && matches!(uid, Some(value) if value == expected_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_boot_binding_rule(deleting, ready, result)))]
pub fn startup_boot_can_bind(deleting: bool, ready: Option<bool>) -> bool {
    !deleting && ready == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_cold_member_rule(name, claim_name, result)))]
pub fn startup_cold_member(name: &str, claim_name: &str) -> bool {
    name == claim_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_condition_rule(kind, status, result)))]
pub fn startup_ready_condition(kind: &str, status: &str) -> bool {
    kind == "Ready" && status == "True"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_has_ready_condition_rule(conditions@, result)))]
pub fn startup_has_ready_condition(conditions: &[(&str, &str)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= conditions@.len(),
            startup_nonready_prefix(conditions@, index as int),
        decreases conditions@.len() - index,
    ))]
    while index < conditions.len() {
        let (kind, status) = conditions[index];
        if startup_ready_condition(kind, status) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_history_phase_rule(deleting, phase, ready, result)))]
pub fn startup_history_phase(deleting: bool, phase: Option<&str>, ready: bool) -> bool {
    !deleting && matches!(phase, Some(value) if value == "Running") && ready
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_history_binding_rule(ready, restart, expected_restart, process, expected_process, previous, exit, result)))]
pub fn startup_history_binding(
    ready: bool,
    restart: i32,
    expected_restart: Option<i32>,
    process: &str,
    expected_process: Option<&str>,
    previous: Option<&str>,
    exit: i32,
) -> bool {
    ready
        && expected_restart == Some(restart)
        && matches!(expected_process, Some(id) if id == process)
        && matches!(previous, Some(id) if !id.is_empty() && id != process)
        && exit != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_prior_or_current_rule(current, prior, waiting_reason, result)))]
pub fn startup_prior_or_current<'a, T>(
    current: Option<&'a T>,
    prior: Option<&'a T>,
    waiting_reason: Option<&str>,
) -> Option<&'a T> {
    match current {
        Some(current) => Some(current),
        None if matches!(waiting_reason, Some(value) if value == "CrashLoopBackOff") => prior,
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_birth_order_rule(older, newer, result)))]
pub fn startup_birth_order(older: i128, newer: i128) -> bool {
    older <= newer
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_history_can_sample_rule(finished, current_started, result)))]
pub fn startup_history_can_sample(finished: i128, current_started: i128) -> bool {
    finished <= current_started
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_history_time_rule(started, finished, current_started, now, result)))]
pub fn startup_history_time(
    started: i128,
    finished: i128,
    current_started: i128,
    now: Option<i128>,
) -> bool {
    started <= finished
        && startup_history_can_sample(finished, current_started)
        && matches!(now, Some(now) if current_started <= now)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_exhaustion_rule(deleting, ready, restart, start_limit, failed, process, result)))]
pub fn startup_exhaustion_count(
    deleting: bool,
    ready: bool,
    restart: i32,
    start_limit: u32,
    failed: bool,
    process: &str,
) -> Option<u32> {
    if !startup_exhaustion_eligible(deleting, Some(ready)) || restart < 0 {
        return None;
    }
    let starts = restart as u32 + 1;
    if starts >= start_limit && failed && !process.is_empty() {
        Some(starts)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_exhaustion_eligible_rule(deleting, ready, result)))]
pub fn startup_exhaustion_eligible(deleting: bool, ready: Option<bool>) -> bool {
    !deleting && !matches!(ready, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_failure_class_rule(reason, signal, exit, result)))]
pub fn startup_failure_class(
    reason: Option<&str>,
    signal: Option<i32>,
    exit: i32,
) -> (bool, StartupFailureRoute) {
    if matches!(reason, Some(value) if value == "OOMKilled") {
        (true, StartupFailureRoute::OutOfMemory)
    } else if matches!(signal, Some(signal) if signal != 0) {
        (exit != 0, StartupFailureRoute::Terminated)
    } else {
        (exit != 0, StartupFailureRoute::ExitedBeforeServing)
    }
}
