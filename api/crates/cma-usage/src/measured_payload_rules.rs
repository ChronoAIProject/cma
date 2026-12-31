#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_payload_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_event_cutoff_rule(minute, result)
))]
pub fn payload_event_cutoff(minute: u64) -> Option<u64> {
    minute.checked_add(60)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_fact_end_rule(start_ms, result)
))]
pub fn payload_fact_end(start_ms: u64) -> Option<u64> {
    start_ms.checked_add(60_000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_milliseconds_rule(seconds, result)
))]
pub fn payload_milliseconds(seconds: u64) -> Option<u64> {
    seconds.checked_mul(1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_event_sequence_rule(now, cutoff, previous, result)
))]
pub fn payload_event_sequence(now: u64, cutoff: u64, previous: u64) -> Option<u64> {
    if now < cutoff || previous >= i64::MAX as u64 {
        None
    } else {
        Some(previous + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_historical_gap_rule(tracking, capture, result)
))]
pub fn payload_historical_gap(tracking: u64, capture: u64) -> Option<(u64, u64)> {
    if tracking < capture {
        Some((tracking, capture))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures payload_metric_order_rule(metrics, result)
))]
pub fn payload_metric_order<T>(metrics: &[T; 3]) -> (&T, &T, &T) {
    (&metrics[0], &metrics[1], &metrics[2])
}
