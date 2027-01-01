#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("window_spec.rs");

/// The recorded time, watermark and storage identity identify one exact sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeActivityStamp<'a> {
    pub capture_started_at_ms: i64,
    pub capture_completed_at_ms: i64,
    pub watermark_seconds: u32,
    pub watermark_increment: u32,
    pub storage_incarnation: &'a str,
}

impl RuntimeActivityStamp<'_> {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_activity_stamp_rule(self, other, result)))]
    pub fn matches_retained(&self, other: &Self) -> bool {
        self.capture_started_at_ms == other.capture_started_at_ms
            && self.capture_completed_at_ms == other.capture_completed_at_ms
            && self.watermark_seconds == other.watermark_seconds
            && self.watermark_increment == other.watermark_increment
            && self.storage_incarnation == other.storage_incarnation
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNTIME_ACTIVITY_QUIET_MS: i64 = 900_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNTIME_ACTIVITY_MAX_AGE_MS: i64 = 30_000;

/// A malformed or unrepresentable expiry invalidates the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_lease_rule(expiry, at_ms, result)))]
pub fn capture_lease_active(expiry: Option<u64>, at_ms: i64) -> Option<bool> {
    let seconds = expiry?;
    if seconds > i64::MAX as u64 / 1_000 {
        return None;
    }
    Some(seconds as i64 * 1_000 > at_ms)
}

/// Convert capture milliseconds to an unsigned whole-second watermark.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_watermark_seconds_rule(at_ms, result)))]
pub fn capture_watermark_seconds(at_ms: i64) -> Option<u32> {
    let seconds = at_ms / 1_000;
    if seconds < 0 || seconds > i64::from(u32::MAX) {
        return None;
    }
    Some(seconds as u32)
}

/// An observation must start after the epoch and finish within five seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_interval_rule(start, completed, result)))]
pub fn valid_capture_interval(start: i64, completed: i64) -> bool {
    start > 0 && completed >= start && completed - start <= 5_000
}

/// Use the shortest possible quiet period and the oldest possible final sample.
/// Refuse when any timestamp adjustment or interval overflows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_window_rule(first_end, last_start, last_end, uncertainty, at, result)))]
pub fn activity_window_is_current(
    first_end: i64,
    last_start: i64,
    last_end: i64,
    uncertainty: u32,
    at: i64,
) -> bool {
    let uncertainty = i64::from(uncertainty);
    let Some(start_latest) = first_end.checked_add(uncertainty) else {
        return false;
    };
    let Some(end_earliest) = last_start.checked_sub(uncertainty) else {
        return false;
    };
    let Some(end_latest) = last_end.checked_add(uncertainty) else {
        return false;
    };
    let Some(quiet) = end_earliest.checked_sub(start_latest) else {
        return false;
    };
    let Some(age) = at.checked_sub(end_earliest) else {
        return false;
    };
    quiet >= RUNTIME_ACTIVITY_QUIET_MS && at >= end_latest && age <= RUNTIME_ACTIVITY_MAX_AGE_MS
}
