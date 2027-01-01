verus! {

pub open spec fn worker_start_rule(enabled: bool, start: WorkerStart) -> bool {
    enabled <==> start is CheckCircuit
}

pub open spec fn worker_window_rule(lane: Lane, at: u64, window: &WorkerWindow) -> bool {
    let today = (at as int / 86_400) * 86_400;
    let last_hour = (at as int / 3_600) * 3_600;
    let first = if lane is Live || today == 0 { today } else { today - 86_400 };
    let cutoff = window.newest.to as int;
    &&& window.newest.from == first
    &&& window.oldest_day == if today >= 2_592_000 { today - 2_592_000 } else { 0 }
    &&& (if last_hour <= first + 3_600 { cutoff == first + 3_600 }
         else if last_hour >= first + 86_400 { cutoff == first + 86_400 }
         else { cutoff == last_hour })
}

pub open spec fn valid_worker_progress(saved: SavedProgress<'_>) -> bool {
    let from = saved.range.from as int;
    let until = saved.range.to as int;
    &&& from % 86_400 == 0
    &&& from + 32 * 86_400 <= (i64::MAX as int) / 1000
    &&& until % 3_600 == 0
    &&& from <= until <= from + 86_400
    &&& saved.after matches Some(after) ==> 1 <= after@.len() <= 256
}

pub open spec fn worker_progress_rule(
    lane: Lane,
    window: &WorkerWindow,
    saved: Option<SavedProgress<'_>>,
    result: Result<bool>,
) -> bool {
    let invalid = saved matches Some(progress) && !valid_worker_progress(progress);
    let resume = saved matches Some(progress)
        && valid_worker_progress(progress)
        && !progress.complete
        && window.oldest_day <= progress.range.from <= window.newest.from
        && (lane is Live ==> progress.range.from == window.newest.from);
    &&& result == Err(MetricsError::Unavailable) <==> invalid
    &&& result == Ok(true) <==> resume
    &&& result == Ok(false) <==> !invalid && !resume
}

pub open spec fn worker_advance_rule(
    lane: Lane,
    day: u64,
    oldest: u64,
    end: WorkerPageEnd,
    next: WorkerAdvance,
) -> bool {
    let prior = end is Exhausted && lane is Backfill && day > oldest;
    &&& (next is KeepPage) <==> end is Lookahead
    &&& (next is PriorDay) <==> prior
    &&& (next is Complete) <==> end is FirstEmpty || (end is Exhausted && !prior)
    &&& next matches WorkerAdvance::PriorDay(range) ==>
        range.from + 86_400 == day && range.to == day
}

pub open spec fn worker_page_limit_rule(page_size: i64, limit: (i64, u32)) -> bool {
    limit.0 == page_size + 1 && limit.1 == limit.0
}

pub open spec fn worker_state_seek_rule(after: Option<&str>, seek: &WorkerStateSeek<'_>) -> bool {
    &&& seek.after == after
    &&& seek.field@ == "_id"@
    &&& seek.exclusive@ == "$gt"@
    &&& seek.ascending == 1
}

pub open spec fn worker_page_rule(
    page_size: i64,
    fetched: usize,
    has_after: bool,
    page: (usize, WorkerPageEnd),
) -> bool {
    &&& page.0 <= fetched && page.0 <= page_size
    &&& page.0 == fetched || page.0 == page_size
    &&& page.1 is Lookahead <==> page.0 < fetched
    &&& page.1 is FirstEmpty <==> !has_after && fetched == 0
}

pub open spec fn worker_retry_rule(page_size: i64, error: &MetricsError, next: Option<i64>) -> bool {
    &&& next.is_some() <==> (*error is Busy && page_size > 1)
    &&& next matches Some(size) ==> 1 <= size < page_size && 2 * size <= page_size < 2 * (size + 1)
}

pub open spec fn worker_check_boundary_rule(
    source: Result<bool>,
    version: Option<i32>,
    retained: u64,
    requested: u64,
    result: Result<bool>,
) -> bool {
    let eligible = source == Ok(true) && version == Some(3) && requested <= retained;
    &&& source matches Err(error) ==> result == Err(error)
    &&& result == Ok(true) <==> eligible
    &&& result == Ok(false) <==> source.is_ok() && !eligible
}

pub open spec fn worker_cache_rule(
    prepared: Option<bool>,
    retained: (u64, u64),
    live: (u64, u64),
    result: Result<bool>,
) -> bool {
    let reusable = prepared == Some(true);
    let ahead = retained.0 > live.0 || retained.1 > live.1;
    &&& result == Ok(true) <==> reusable
    &&& result == Ok(false) <==> !reusable && !ahead
    &&& result == Err(MetricsError::Unavailable) <==> !reusable && ahead
}

pub open spec fn worker_source_range_rule(requested: Range, source: Option<Range>) -> bool {
    &&& source.is_some() <==> requested.from != requested.to
    &&& source matches Some(day) ==> day.from == requested.from && day.to - day.from == 86_400
}

pub open spec fn worker_count_rows_rule(counted: usize, next: usize, count: usize) -> bool {
    count == counted as int + next as int
}

}
