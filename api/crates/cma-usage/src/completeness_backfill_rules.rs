//! Decisions for allocated completeness backfill.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_backfill_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_minute_choice_rule(cursor, due, retry_turn, last_end, result)
))]
pub fn backfill_minute_choice(
    cursor: u64,
    due: Option<u64>,
    retry_turn: Option<bool>,
    last_end: u64,
) -> (u64, bool) {
    let cursor_end = match cursor.checked_add(60) {
        Some(end) => end,
        None => u64::MAX,
    };
    match due {
        Some(minute) if matches!(retry_turn, Some(true)) || cursor_end > last_end => (minute, true),
        _ => (cursor, false),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_progress_rule(cursor, minute_end, retrying, result)
))]
pub fn backfill_progress(cursor: u64, minute_end: u64, retrying: bool) -> (u64, bool) {
    let next = if retrying { cursor } else { minute_end };
    (next, !retrying)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_cursor_rule(stored, capture_start, result)
))]
pub fn backfill_cursor(stored: Option<Option<i64>>, capture_start: u64) -> Option<u64> {
    match stored {
        None => Some(capture_start / 60 * 60),
        Some(Some(value)) if value >= 0 => Some(value as u64),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_scope_start_rule(minute, capture_start, scope_end, lifecycle_complete, result)
))]
pub fn backfill_scope_start(
    minute: u64,
    capture_start: u64,
    scope_end: u64,
    lifecycle_complete: bool,
) -> (u64, bool) {
    let start = minute.max(capture_start);
    (start, start >= scope_end || (start > minute && !lifecycle_complete))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BackfillFenceCoordinates {
    pub source_revision: i64,
    pub projected_revision: Option<i64>,
    pub sequence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_fence_coordinates_rule(enabled, source, projected, sequence, result)
))]
pub fn backfill_fence_coordinates(
    enabled: bool,
    source: u64,
    projected: Option<u64>,
    sequence: u64,
) -> Result<Option<BackfillFenceCoordinates>, ()> {
    if !enabled {
        return Ok(None);
    }
    if source > i64::MAX as u64 || sequence > i64::MAX as u64 {
        return Err(());
    }
    let projected_revision = match projected {
        Some(revision) if revision > i64::MAX as u64 => return Err(()),
        Some(revision) => Some(revision as i64),
        None => None,
    };
    Ok(Some(BackfillFenceCoordinates {
        source_revision: source as i64,
        projected_revision,
        sequence: sequence as i64,
    }))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_source_page_rule(enabled, namespace, after, result)
))]
pub fn backfill_source_page<'a>(
    enabled: bool,
    namespace: &'a str,
    after: &'a str,
) -> Option<(&'a str, &'a str, i64)> {
    if enabled {
        Some((namespace, after, 32))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_prefix_successor_rule(revision, latest, result)
))]
pub fn backfill_prefix_successor(revision: u64, latest: u64) -> Option<u64> {
    if revision < latest {
        Some(revision + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_pending_link_rule(prior, revision, result)
))]
pub fn backfill_pending_link(prior: Option<u64>, revision: u64) -> bool {
    matches!(prior, Some(actual) if actual == revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_previous_part_rule(first, result)
))]
pub fn backfill_previous_part(first: u64) -> Option<u64> {
    if first > 2 {
        Some(first - 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_run_rule(enabled, stream, result)
))]
pub fn backfill_run(enabled: bool, stream: &str) -> Option<&str> {
    if enabled { Some(stream) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_overlap_read_rule(caught_up, revision, scope_end, result)
))]
pub fn backfill_overlap_read(caught_up: bool, revision: u64, scope_end: u64) -> Option<(u64, u64)> {
    if caught_up { None } else { Some((revision, scope_end)) }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backfill_prefix_allowed_rule(overlapping, result)
))]
pub fn backfill_prefix_allowed<T>(overlapping: &Option<T>) -> bool {
    overlapping.is_none()
}
