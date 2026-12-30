use super::{PoolLatencySample, Totals};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Fixed inclusive bounds preserve the 25 ms decision threshold without samples.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DURATION_BOUNDS_US: [u64; 10] = [
    1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000,
];

/// Rule — Bucket a duration at the first inclusive bound, preserving nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures duration_bucket_rule(nanos, index)))]
pub fn duration_bucket(nanos: u128) -> usize {
    if nanos <= DURATION_BOUNDS_US[0] as u128 * 1_000 {
        0
    } else if nanos <= DURATION_BOUNDS_US[1] as u128 * 1_000 {
        1
    } else if nanos <= DURATION_BOUNDS_US[2] as u128 * 1_000 {
        2
    } else if nanos <= DURATION_BOUNDS_US[3] as u128 * 1_000 {
        3
    } else if nanos <= DURATION_BOUNDS_US[4] as u128 * 1_000 {
        4
    } else if nanos <= DURATION_BOUNDS_US[5] as u128 * 1_000 {
        5
    } else if nanos <= DURATION_BOUNDS_US[6] as u128 * 1_000 {
        6
    } else if nanos <= DURATION_BOUNDS_US[7] as u128 * 1_000 {
        7
    } else if nanos <= DURATION_BOUNDS_US[8] as u128 * 1_000 {
        8
    } else if nanos <= DURATION_BOUNDS_US[9] as u128 * 1_000 {
        9
    } else {
        10
    }
}

/// Rule — Zero disables following. The final microsecond of a live window is included.
#[cfg_attr(verus_keep_ghost, verus_spec(emit => ensures follow_window_rule(until_us, event_us, emit)))]
pub fn follow_window_contains(until_us: u64, event_us: u64) -> bool {
    until_us != 0 && event_us <= until_us
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_GROUPS: usize = 1024;

/// Rule — At capacity only existing keys retain their own group.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures group_limit_rule(groups, full)))]
pub fn group_limit_reached(groups: usize) -> bool {
    groups >= MAX_GROUPS
}

/// Rule — The ordinary summary window is ready at ten seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures summary_window_rule(elapsed_ns, ready)))]
pub fn window_ready(elapsed_ns: u128) -> bool {
    elapsed_ns >= 10_000_000_000
}

/// Rule — Preserve the whole microsecond count up to the unsigned counter ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(micros => ensures bounded_micros_rule(whole_us, micros)))]
pub fn bounded_micros(whole_us: u128) -> u64 {
    whole_us.min(u128::from(u64::MAX)) as u64
}

/// Rule — Count this observation exactly once and saturate each sum independently.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    sample_totals_rule(*old(totals), *final(totals), micros, docs, failed, command, outcome_known)
))]
pub fn record_sample(
    totals: &mut Totals,
    micros: u64,
    docs: Option<u64>,
    failed: bool,
    command: bool,
    outcome_known: bool,
) {
    totals.count = totals.count.saturating_add(1);
    totals.total_us = totals.total_us.saturating_add(micros);
    totals.max_us = totals.max_us.max(micros);
    totals.docs = totals.docs.saturating_add(docs.unwrap_or(0));
    totals.docs_known = totals
        .docs_known
        .saturating_add(if docs.is_some() { 1 } else { 0 });
    totals.outcomes_unknown = totals
        .outcomes_unknown
        .saturating_add(if command && !outcome_known { 1 } else { 0 });
    totals.failures = totals.failures.saturating_add(if failed { 1 } else { 0 });
}

/// Rule — Retain a recognized MongoDB command name and use a fixed label for every other name.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures command_label_rule(name, label)))]
pub fn command_label(name: &str) -> &'static str {
    if name == "find" {
        return "find";
    }
    if name == "getMore" {
        return "getMore";
    }
    if name == "aggregate" {
        return "aggregate";
    }
    if name == "insert" {
        return "insert";
    }
    if name == "update" {
        return "update";
    }
    if name == "delete" {
        return "delete";
    }
    if name == "findAndModify" {
        return "findAndModify";
    }
    if name == "commitTransaction" {
        return "commitTransaction";
    }
    if name == "abortTransaction" {
        return "abortTransaction";
    }
    if name == "killCursors" {
        return "killCursors";
    }
    if name == "count" {
        return "count";
    }
    if name == "distinct" {
        return "distinct";
    }
    if name == "ping" {
        return "ping";
    }
    if name == "hello" {
        return "hello";
    }
    if name == "listCollections" {
        return "listCollections";
    }
    if name == "listIndexes" {
        return "listIndexes";
    }
    if name == "createIndexes" {
        return "createIndexes";
    }
    if name == "collMod" {
        return "collMod";
    }
    if name == "create" {
        return "create";
    }
    if name == "drop" {
        return "drop";
    }
    if name == "dropDatabase" {
        return "dropDatabase";
    }
    "other"
}

/// Rule — Return only the fixed diagnostic class of a recognized MongoDB driver exception.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures exception_label_rule(kind, label)))]
pub fn exception_label(kind: &str) -> &'static str {
    if kind == "Command" {
        return "command";
    }
    if kind == "Io" {
        return "io";
    }
    if kind == "ConnectionPoolCleared" {
        return "pool_cleared";
    }
    if kind == "ServerSelection" {
        return "server_selection";
    }
    if kind == "DnsResolve" {
        return "dns";
    }
    if kind == "InvalidResponse" {
        return "invalid_response";
    }
    if kind == "Write" {
        return "write";
    }
    if kind == "Authentication" {
        return "authentication";
    }
    if kind == "Transaction" {
        return "transaction";
    }
    if kind == "Bson" || kind == "BsonDeserialization" || kind == "BsonSerialization" {
        return "bson";
    }
    "other"
}

/// Rule — Admit exactly the signed span values representable by a driver connection ID.
#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures connection_id_rule(value, id)))]
pub fn connection_id(value: i64) -> Option<u32> {
    if (0..=u32::MAX as i64).contains(&value) {
        Some(value as u32)
    } else {
        None
    }
}

/// Rule — Admit exactly the signed span values representable by a TCP port.
#[cfg_attr(verus_keep_ghost, verus_spec(port => ensures connection_port_rule(value, port)))]
pub fn connection_port(value: i64) -> Option<u16> {
    if (0..=u16::MAX as i64).contains(&value) {
        Some(value as u16)
    } else {
        None
    }
}

/// Rule — Admit only below the tracking cap and label occupancy using the event's server.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_checkout_rule(
    tracking_incomplete, tracked_count, tracking_limit, server_occupancy, server_limit, result
)))]
pub fn checkout_admission(
    tracking_incomplete: bool,
    tracked_count: usize,
    tracking_limit: usize,
    server_occupancy: usize,
    server_limit: u32,
) -> (&'static str, bool) {
    let track = tracked_count < tracking_limit;
    let pool_state = if tracking_incomplete || !track {
        "unknown"
    } else if server_occupancy >= server_limit.saturating_sub(1) as usize {
        "at_limit"
    } else {
        "below_limit"
    };
    (pool_state, track)
}

/// Rule — The bucket is the number of inclusive pool latency limits exceeded.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures pool_latency_bucket_rule(micros, index)))]
pub fn pool_latency_bucket(micros: u64) -> usize {
    if micros <= 1_000 {
        0
    } else if micros <= 5_000 {
        1
    } else if micros <= 25_000 {
        2
    } else if micros <= 100_000 {
        3
    } else if micros <= 250_000 {
        4
    } else if micros <= 1_000_000 {
        5
    } else {
        6
    }
}

/// Rule — Count one observation, preserving the maximum and saturating every sum.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    pool_latency_sample_rule(*old(sample), *final(sample), whole_us, failed)
))]
pub fn record_pool_latency(sample: &mut PoolLatencySample, whole_us: u128, failed: bool) {
    let elapsed = bounded_micros(whole_us);
    sample.count = sample.count.saturating_add(1);
    sample.failures = sample.failures.saturating_add(if failed { 1 } else { 0 });
    sample.total_us = sample.total_us.saturating_add(elapsed);
    sample.max_us = sample.max_us.max(elapsed);
    let bucket = pool_latency_bucket(elapsed);
    sample.buckets[bucket] = sample.buckets[bucket].saturating_add(1);
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const WAKE_INTERVAL_NS: u32 = 1_000_000_000;

/// Rule — Resume at the first whole-second deadline strictly after the observed wake.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures wake_delay_rule(lag_ns, delay)))]
pub fn next_wake_delay_ns(lag_ns: u128) -> u32 {
    let phase_ns = (lag_ns % u128::from(WAKE_INTERVAL_NS)) as u32;
    WAKE_INTERVAL_NS - phase_ns
}

/// Rule — Advance the wrapping ordinal and sample exactly at each multiple of the cadence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_sample_ordinal_rule(previous, cadence, result)))]
pub fn diagnostic_sample_ordinal(previous: u64, cadence: u64) -> (u64, bool) {
    let ordinal = previous.wrapping_add(1);
    let sampled = if cadence == 0 {
        ordinal == 0
    } else {
        let remainder = ordinal % cadence;
        remainder == 0
    };
    (ordinal, sampled)
}

/// Rule — Admit below capacity and count every refusal with saturation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_retention_rule(pending, limit, untracked, result)))]
pub fn diagnostic_retention(pending: usize, limit: usize, untracked: u64) -> (bool, u64) {
    let retain_entry = pending < limit;
    let updated = if retain_entry {
        untracked
    } else {
        untracked.saturating_add(1)
    };
    (retain_entry, updated)
}

/// Rule — Emit sampled, slow, or failed events and include the deferred start only for unsampled detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_detail_rule(sampled, elapsed_ns, slow_at_ns, failed, result)))]
pub fn diagnostic_detail(
    sampled: bool,
    elapsed_ns: u128,
    slow_at_ns: u128,
    failed: bool,
) -> (bool, bool) {
    let emit = sampled || elapsed_ns >= slow_at_ns || failed;
    (emit, emit && !sampled)
}
