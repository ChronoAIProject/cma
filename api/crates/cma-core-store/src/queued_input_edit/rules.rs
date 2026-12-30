#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedFingerprint<'a>(pub &'a str);
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedFingerprint<'a>(pub &'a str);

// Rule — Replay uses an exact retained request fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_edit_fingerprint_rule(expected, saved)))]
pub fn same_fingerprint(expected: ExpectedFingerprint<'_>, saved: RetainedFingerprint<'_>) -> bool {
    expected.0 == saved.0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Observation<T, R> {
    Stale,
    Fresh(T),
    Replay(T, R),
}

// Rule — A stale observation refuses both a fresh edit and a retained replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_edit_observation_rule(current, retained, result)))]
pub fn observe<T, R>(current: Option<T>, retained: Option<R>) -> Observation<T, R> {
    match (current, retained) {
        (None, _) => Observation::Stale,
        (Some(current), Some(retained)) => Observation::Replay(current, retained),
        (Some(current), None) => Observation::Fresh(current),
    }
}

// Rule — A committed source revision beyond the caller's observation excludes the older edit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_edit_revision_rule(expected, source)))]
pub fn source_advanced(expected: u64, source: u64) -> bool {
    expected < source
}

// Rule — An edited source command must fall within its retained lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_edit_lane_rule(last, source_order)))]
pub fn lane_contains(last: u64, source_order: u64) -> bool {
    source_order <= last
}

// Rule — Allocate exactly the next lane order within BSON's signed range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_edit_next_rule(last, result)))]
pub fn next_order(last: u64) -> Option<u64> {
    if last >= i64::MAX as u64 {
        None
    } else {
        Some(last + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum QueuedWrite<T> {
    Resources,
    SourceAndLane,
    Audit(T),
    Receipt,
}

// Rule — Finish the resource and source/lane fences before audit and publishing the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_edit_write_rule(audit, result)))]
pub fn receipt_writes<T>(
    audit: Option<T>,
) -> (
    QueuedWrite<T>,
    QueuedWrite<T>,
    Option<QueuedWrite<T>>,
    QueuedWrite<T>,
) {
    let audit = match audit {
        Some(evidence) => Some(QueuedWrite::Audit(evidence)),
        None => None,
    };
    (
        QueuedWrite::Resources,
        QueuedWrite::SourceAndLane,
        audit,
        QueuedWrite::Receipt,
    )
}
