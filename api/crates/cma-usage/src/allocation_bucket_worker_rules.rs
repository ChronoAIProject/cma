//! Progress, page and cache decisions for allocation bucket maintenance.
use crate::{
    allocation_bucket_schema_plan::Lane,
    range::Range,
    sandbox_metrics::{allocation::PROJECTION_VERSION, MetricsError, Result},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_worker_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DAY: u64 = 86_400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HOUR: u64 = 3_600;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerStart {
    LeaveIdle,
    CheckCircuit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures worker_start_rule(enabled, start)))]
pub fn worker_start(enabled: bool) -> WorkerStart {
    if enabled {
        WorkerStart::CheckCircuit
    } else {
        WorkerStart::LeaveIdle
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerWindow {
    pub newest: Range,
    pub oldest_day: u64,
}

/// The clock comes from a nonnegative MongoDB signed millisecond timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    requires at <= i64::MAX as u64 / 1000,
    ensures worker_window_rule(lane, at, &window)
))]
pub fn worker_window(lane: Lane, at: u64) -> WorkerWindow {
    let today = at - at % DAY;
    let hour = at - at % HOUR;
    let day = match lane {
        Lane::Live => today,
        Lane::Backfill => today.saturating_sub(DAY),
    };
    WorkerWindow {
        newest: Range {
            from: day,
            to: (day + DAY).min(hour.max(day + HOUR)),
        },
        oldest_day: today.saturating_sub(30 * DAY),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SavedProgress<'a> {
    pub range: Range,
    pub after: Option<&'a [u8]>,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    worker_progress_rule(lane, window, saved, result)
))]
pub fn worker_progress(
    lane: Lane,
    window: &WorkerWindow,
    saved: Option<SavedProgress<'_>>,
) -> Result<bool> {
    let Some(saved) = saved else {
        return Ok(false);
    };
    let Range { from, to } = saved.range;
    if from % DAY != 0
        || from > i64::MAX as u64 / 1000 - 32 * DAY
        || to % HOUR != 0
        || to < from
        || to > from + DAY
        || match saved.after {
            Some(after) => after.is_empty() || after.len() > 256,
            None => false,
        }
    {
        return Err(MetricsError::Unavailable);
    }
    Ok(!saved.complete
        && from >= window.oldest_day
        && from <= window.newest.from
        && (matches!(lane, Lane::Backfill) || from == window.newest.from))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerAdvance {
    KeepPage,
    PriorDay(Range),
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerPageEnd {
    Lookahead,
    FirstEmpty,
    Exhausted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires day % 86_400 == 0,
    ensures worker_advance_rule(lane, day, oldest_day, page_end, next)
))]
pub fn worker_advance(
    lane: Lane,
    day: u64,
    oldest_day: u64,
    page_end: WorkerPageEnd,
) -> WorkerAdvance {
    match page_end {
        WorkerPageEnd::FirstEmpty => WorkerAdvance::Complete,
        WorkerPageEnd::Lookahead => WorkerAdvance::KeepPage,
        WorkerPageEnd::Exhausted if matches!(lane, Lane::Backfill) && day > oldest_day => {
            WorkerAdvance::PriorDay(Range {
                from: day - DAY,
                to: day,
            })
        }
        WorkerPageEnd::Exhausted => WorkerAdvance::Complete,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    requires 1 <= page_size <= 4,
    ensures worker_page_limit_rule(page_size, limit)
))]
pub fn worker_page_limit(page_size: i64) -> (i64, u32) {
    (page_size + 1, (page_size + 1) as u32)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkerStateSeek<'a> {
    pub after: Option<&'a str>,
    pub field: &'static str,
    pub exclusive: &'static str,
    pub ascending: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(seek => ensures worker_state_seek_rule(after, &seek)))]
pub fn worker_state_seek(after: Option<&str>) -> WorkerStateSeek<'_> {
    WorkerStateSeek {
        after,
        field: "_id",
        exclusive: "$gt",
        ascending: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(page =>
    requires 1 <= page_size <= 4,
    ensures worker_page_rule(page_size, fetched, has_after, page)
))]
pub fn worker_page(page_size: i64, fetched: usize, has_after: bool) -> (usize, WorkerPageEnd) {
    let size = page_size as usize;
    let end = if fetched > size {
        WorkerPageEnd::Lookahead
    } else if !has_after && fetched == 0 {
        WorkerPageEnd::FirstEmpty
    } else {
        WorkerPageEnd::Exhausted
    };
    (size.min(fetched), end)
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires 1 <= page_size <= 4,
    ensures worker_retry_rule(page_size, error, next)
))]
pub fn worker_retry(page_size: i64, error: &MetricsError) -> Option<i64> {
    if matches!(error, MetricsError::Busy) && page_size > 1 {
        Some(page_size / 2)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    worker_check_boundary_rule(source, version, retained_through, requested_through, result)
))]
pub fn worker_check_boundary(
    source: Result<bool>,
    version: Option<i32>,
    retained_through: u64,
    requested_through: u64,
) -> Result<bool> {
    match source {
        Err(error) => Err(error),
        Ok(matches) => Ok(matches
            && version == Some(PROJECTION_VERSION)
            && retained_through >= requested_through),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    worker_cache_rule(prepared, retained, live, result)
))]
pub fn worker_cache(
    prepared: Option<bool>,
    retained: (u64, u64),
    live: (u64, u64),
) -> Result<bool> {
    if prepared == Some(true) {
        Ok(true)
    } else if retained.0 > live.0 || retained.1 > live.1 {
        Err(MetricsError::Unavailable)
    } else {
        Ok(false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    requires requested.from <= u64::MAX - 86_400,
    ensures worker_source_range_rule(requested, source)
))]
pub fn worker_source_range(requested: Range) -> Option<Range> {
    if requested.from == requested.to {
        None
    } else {
        Some(Range {
            from: requested.from,
            to: requested.from + DAY,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(count =>
    requires next <= usize::MAX - counted,
    ensures worker_count_rows_rule(counted, next, count)
))]
pub fn worker_count_rows(counted: usize, next: usize) -> usize {
    counted + next
}
