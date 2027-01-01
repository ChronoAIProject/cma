//! Decisions for the process-local native startup breaker.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_breaker_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const START_LIMIT: u32 = 3;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RECORDS: usize = 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FIRST_PROBE_SECONDS: u64 = 15 * 60;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PROBE_SECONDS: u64 = 60 * 60;
// Allow for the 90-second extended desktop startup budget.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const FAST_STARTUP_NANOS: u128 = 120_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_restart_limit_rule(restarts, result)))]
pub fn startup_restart_limit(restarts: u32) -> bool {
    restarts >= START_LIMIT
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_recovery_history_rule(restarts, elapsed_nanos, result)))]
pub fn startup_recovery_history(restarts: u32, elapsed_nanos: u128) -> bool {
    startup_restart_limit(restarts) && elapsed_nanos > 0 && elapsed_nanos < FAST_STARTUP_NANOS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_record_eviction_rule(count, recorded, result)))]
pub fn startup_record_eviction(count: usize, recorded: bool) -> bool {
    count >= MAX_RECORDS && !recorded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_boot_replaced_rule(recorded, current, result)))]
pub fn startup_boot_replaced(recorded: Option<&str>, current: &str) -> bool {
    matches!(recorded, Some(boot) if boot != current)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_evidence_needed_rule(boot, current_boot, inspected, delivered, current, result)))]
pub fn startup_evidence_needed(
    boot: &str,
    current_boot: &str,
    inspected: bool,
    delivered: (&str, u32),
    current: (&str, u32),
) -> bool {
    boot == current_boot && !inspected && (delivered.0 != current.0 || current.1 > delivered.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_waiting_evidence_rule(boot, current_boot, inspected, delivered_process, observed_process, result)))]
pub fn startup_waiting_matches(
    boot: &str,
    current_boot: &str,
    inspected: bool,
    delivered_process: &str,
    observed_process: &str,
) -> bool {
    boot == current_boot && !inspected && delivered_process == observed_process
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_delivery_pending_rule(inspected, result)))]
pub fn startup_delivery_pending(inspected: Option<bool>) -> bool {
    inspected == Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_fast_failure_rule(delivered, observed, failed, elapsed_nanos, result)))]
pub fn startup_fast_failure(
    delivered: &str,
    observed: &str,
    failed: bool,
    elapsed_nanos: i128,
) -> bool {
    delivered == observed && failed && elapsed_nanos <= FAST_STARTUP_NANOS as i128
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_count_failure_rule(previous, relearned, open, result)))]
pub fn startup_count_failure(previous: u32, relearned: bool, open: bool) -> (u32, bool) {
    let count = if previous == u32::MAX {
        previous
    } else {
        previous + 1
    };
    (count, !open && (relearned || startup_restart_limit(count)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_probe_pending_rule(remaining_nanos, result)))]
pub fn startup_probe_pending(remaining_nanos: Option<u128>) -> bool {
    matches!(remaining_nanos, Some(remaining) if remaining > 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_probe_backoff_rule(interval_seconds, result)))]
pub fn startup_probe_backoff(interval_seconds: u64) -> u64 {
    if interval_seconds >= MAX_PROBE_SECONDS / 2 {
        MAX_PROBE_SECONDS
    } else {
        interval_seconds * 2
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_record_matches_rule(recorded, observed, result)))]
pub fn startup_record_matches(recorded: (&str, &str, u64), observed: (&str, &str, u64)) -> bool {
    recorded.0 == observed.0 && recorded.1 == observed.1 && recorded.2 == observed.2
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_incarnation_matches_rule(recorded, observed, result)))]
pub fn startup_incarnation_matches(
    recorded: (&str, &str, u32),
    observed: (&str, &str, u32),
) -> bool {
    recorded.0 == observed.0 && recorded.1 == observed.1 && recorded.2 == observed.2
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_replace_delivery_rule(recorded, observed, result)))]
pub fn startup_replace_delivery(
    recorded: Option<(&str, &str, u32)>,
    observed: (&str, &str, u32),
) -> bool {
    match recorded {
        None => true,
        Some(recorded) => {
            observed.2 >= recorded.2 && !startup_incarnation_matches(recorded, observed)
        }
    }
}
