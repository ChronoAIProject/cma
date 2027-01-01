//! Eligibility to revisit a legacy reconciliation park.

use super::super::reconciliation_reason::{
    Reason, INVALID_EVIDENCE_CODE, STOP_RUNTIME_REPLACED, STOP_SOURCE_SETTLED, STOP_TURN_CHANGED,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures unchecked_reconciliation_park_rule(reason, parked, checked, recheck, eligible)))]
pub fn requires_predecessor_check(
    reason: &str,
    parked: Option<bool>,
    checked: Option<bool>,
    recheck: Option<&str>,
) -> bool {
    parked == Some(true)
        && !(checked == Some(true) && matches!(recheck, Some(stored) if stored == reason))
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures reconciliation_target_loss_priority_rule(current, original, reason)))]
pub fn select_target_loss(current: Option<&str>, original: Option<&str>) -> Option<Reason> {
    if matches!(current, Some(code) if code == STOP_RUNTIME_REPLACED)
        || matches!(original, Some(code) if code == STOP_RUNTIME_REPLACED)
    {
        Some(Reason::StopResponseRuntimeReplaced)
    } else if matches!(current, Some(code) if code == STOP_TURN_CHANGED)
        || matches!(original, Some(code) if code == STOP_TURN_CHANGED)
    {
        Some(Reason::StopResponseTurnChanged)
    } else if matches!(current, Some(code) if code == STOP_SOURCE_SETTLED)
        || matches!(original, Some(code) if code == STOP_SOURCE_SETTLED)
    {
        Some(Reason::StopResponseSourceSettled)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredDisposition {
    Inactive,
    Parked { review: bool },
    Deferred(i64),
}

// Rule — A permanent park takes precedence over every retry timestamp and only invalid evidence needs review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_park_disposition_rule(parked, retry_after, reason, result)))]
pub fn stored_disposition(
    parked: Option<bool>,
    retry_after: Option<i64>,
    reason: Option<&str>,
) -> StoredDisposition {
    if parked == Some(true) {
        StoredDisposition::Parked {
            review: matches!(reason, Some(code) if code == INVALID_EVIDENCE_CODE),
        }
    } else {
        match retry_after {
            Some(until) => StoredDisposition::Deferred(until),
            None => StoredDisposition::Inactive,
        }
    }
}

// Rule — A deferred row blocks only while its retry timestamp is strictly later than the clock sample.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked => ensures stored_park_blocked_rule(disposition, now, blocked)))]
pub fn blocked_at(disposition: StoredDisposition, now: Option<i64>) -> bool {
    match disposition {
        StoredDisposition::Parked { .. } => true,
        StoredDisposition::Deferred(until) => matches!(now, Some(now) if until > now),
        StoredDisposition::Inactive => false,
    }
}

// Rule — Select only the current stored marker with version one and its original revision and dispatch sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires current_marker_answers(version, marker_revision, row_revision, missing_revision, marker_sequence, dispatch_sequence, equal),
    ensures current_reconciliation_marker_rule(version, marker_revision, row_revision,
        missing_revision, marker_sequence, dispatch_sequence, equal, current)
))]
#[allow(clippy::too_many_arguments)]
pub fn current_marker<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    version: Option<i32>,
    marker_revision: Option<&'a T>,
    row_revision: Option<&'a T>,
    missing_revision: &'a T,
    marker_sequence: Option<&'a T>,
    dispatch_sequence: Option<&'a T>,
    equal: F,
) -> bool {
    if version != Some(1) {
        return false;
    }
    let Some(revision) = marker_revision else {
        return false;
    };
    let actual_revision = match row_revision {
        Some(value) => value,
        None => missing_revision,
    };
    if !equal(revision, actual_revision) {
        return false;
    }
    match (marker_sequence, dispatch_sequence) {
        (None, _) => true,
        (Some(expected), Some(actual)) => equal(expected, actual),
        (Some(_), None) => false,
    }
}
