use cma_usage::{
    allocation_bucket_schema_plan::Lane,
    allocation_bucket_worker_rules::*,
    sandbox_metrics::{MetricsError, Range},
};
use vstd::prelude::*;

verus! {

pub fn worker_does_no_circuit_or_claim_work_when_disabled() {
    let disabled = worker_start(false);
    let enabled = worker_start(true);
    assert(disabled is LeaveIdle && enabled is CheckCircuit); // checks worker_start_rule as worker_start with allocation_bucket_worker_client::worker_does_no_circuit_or_claim_work_when_disabled in allocation_bucket_worker_boundary::maintenance_switch_and_empty_window_keep_the_worker_idle
}

pub fn worker_utc_window_keeps_live_and_backfill_distinct() {
    let at = 3_463_201;
    let live = worker_window(Lane::Live, at);
    let backfill = worker_window(Lane::Backfill, at);
    let epoch = worker_window(Lane::Backfill, 0);
    assert(live.oldest_day == 864_000 && backfill.oldest_day == 864_000 // checks worker_window_rule as worker_window with allocation_bucket_worker_client::worker_utc_window_keeps_live_and_backfill_distinct in allocation_bucket_worker_boundary::worker_windows_and_restarts_preserve_exact_cutoffs
        && live.newest == (Range { from: 3_456_000, to: 3_463_200 })
        && backfill.newest == (Range { from: 3_369_600, to: 3_456_000 })
        && epoch.newest == (Range { from: 0, to: 3_600 }));
}

pub fn worker_progress_refuses_malformed_even_if_complete() {
    let window = WorkerWindow {
        newest: Range { from: 172_800, to: 180_000 },
        oldest_day: 0,
    };
    let malformed = SavedProgress {
        range: Range { from: 86_400, to: 86_401 }, after: None, complete: true,
    };
    let refused = worker_progress(Lane::Backfill, &window, Some(malformed));
    let yesterday = SavedProgress {
        range: Range { from: 86_400, to: 90_000 }, after: Some(b"bucket"), complete: false,
    };
    let resumed = worker_progress(Lane::Backfill, &window, Some(yesterday));
    let stale = SavedProgress {
        range: Range { from: 86_400, to: 90_000 }, after: None, complete: false,
    };
    let new_day = worker_progress(Lane::Live, &window, Some(stale));
    assert(refused == Err(MetricsError::Unavailable) && resumed == Ok(true) && new_day == Ok(false)); // checks worker_progress_rule as worker_progress with allocation_bucket_worker_client::worker_progress_refuses_malformed_even_if_complete in allocation_bucket_worker_boundary::worker_windows_and_restarts_preserve_exact_cutoffs
}

pub fn worker_advance_resumes_pages_and_steps_back_only_when_needed() {
    let empty = worker_advance(Lane::Backfill, 172_800, 86_400, WorkerPageEnd::FirstEmpty);
    let resume = worker_advance(Lane::Live, 172_800, 86_400, WorkerPageEnd::Lookahead);
    let lower = worker_advance(Lane::Backfill, 172_800, 86_400, WorkerPageEnd::Exhausted);
    let oldest = worker_advance(Lane::Backfill, 86_400, 86_400, WorkerPageEnd::Exhausted);
    assert(empty is Complete && resume is KeepPage && oldest is Complete // checks worker_advance_rule as worker_advance with allocation_bucket_worker_client::worker_advance_resumes_pages_and_steps_back_only_when_needed in allocation_bucket_worker_boundary::worker_retains_the_exact_page_and_stops_at_oldest_day
        && (lower matches WorkerAdvance::PriorDay(range)
            && range == (Range { from: 86_400, to: 172_800 })));
}

pub fn worker_find_fetches_exactly_one_lookahead() {
    let normal = worker_page_limit(4);
    let smallest = worker_page_limit(1);
    assert(normal == (5, 5) && smallest == (2, 2)); // checks worker_page_limit_rule as worker_page_limit with allocation_bucket_worker_client::worker_find_fetches_exactly_one_lookahead in allocation_bucket_worker_boundary::worker_retains_the_exact_page_and_stops_at_oldest_day
}

pub fn worker_seek_is_ascending_and_excludes_the_last_retained_member() {
    let resumed = worker_state_seek(Some("last member"));
    let first = worker_state_seek(None);
    assert(resumed.after == Some("last member") && first.after.is_none() // checks worker_state_seek_rule as worker_state_seek with allocation_bucket_worker_client::worker_seek_is_ascending_and_excludes_the_last_retained_member in allocation_bucket_worker_boundary::worker_retains_the_exact_page_and_stops_at_oldest_day
        && resumed.field@ == "_id"@ && resumed.exclusive@ == "$gt"@ && resumed.ascending == 1);
}

pub fn worker_page_never_treats_the_lookahead_as_retained() {
    let lookahead = worker_page(4, 5, false);
    let exact = worker_page(4, 4, false);
    let first_empty = worker_page(4, 0, false);
    let later_empty = worker_page(4, 0, true);
    assert(lookahead == (4, WorkerPageEnd::Lookahead) && exact == (4, WorkerPageEnd::Exhausted) // checks worker_page_rule as worker_page with allocation_bucket_worker_client::worker_page_never_treats_the_lookahead_as_retained in allocation_bucket_worker_boundary::worker_retains_the_exact_page_and_stops_at_oldest_day
        && first_empty == (0, WorkerPageEnd::FirstEmpty) && later_empty == (0, WorkerPageEnd::Exhausted));
}

pub fn worker_retry_halves_only_busy_pages_with_room_to_shrink() {
    let first = worker_retry(4, &MetricsError::Busy);
    let second = worker_retry(2, &MetricsError::Busy);
    let final_page = worker_retry(1, &MetricsError::Busy);
    let unavailable = worker_retry(4, &MetricsError::Unavailable);
    assert(first == Some(2) && second == Some(1) && final_page.is_none() && unavailable.is_none()); // checks worker_retry_rule as worker_retry with allocation_bucket_worker_client::worker_retry_halves_only_busy_pages_with_room_to_shrink in allocation_bucket_worker_boundary::worker_retries_only_busy_and_never_uses_incompatible_cache
}

pub fn worker_boundary_check_requires_current_version_and_exactly_enough_coverage() {
    let good = worker_check_boundary(Ok(true), Some(3), 21, 21);
    let version = worker_check_boundary(Ok(true), Some(2), 22, 21);
    let missing = worker_check_boundary(Ok(true), None, 22, 21);
    let short = worker_check_boundary(Ok(true), Some(3), 20, 21);
    let bad_source = worker_check_boundary(Err(MetricsError::Busy), Some(3), 22, 21);
    assert(good == Ok(true) && version == Ok(false) && missing == Ok(false) // checks worker_check_boundary_rule as worker_check_boundary with allocation_bucket_worker_client::worker_boundary_check_requires_current_version_and_exactly_enough_coverage in allocation_bucket_worker_boundary::worker_retries_only_busy_and_never_uses_incompatible_cache
        && short == Ok(false) && bad_source == Err(MetricsError::Busy));
}

pub fn worker_cache_checks_both_watermarks_before_rebuild() {
    let newer_revision = worker_cache(None, (8, 16), (7, 18));
    let newer_observation = worker_cache(Some(false), (6, 19), (7, 18));
    let equal = worker_cache(None, (7, 18), (7, 18));
    let reused = worker_cache(Some(true), (8, 19), (7, 18));
    assert(newer_revision == Err(MetricsError::Unavailable) // checks worker_cache_rule as worker_cache with allocation_bucket_worker_client::worker_cache_checks_both_watermarks_before_rebuild in allocation_bucket_worker_boundary::worker_retries_only_busy_and_never_uses_incompatible_cache
        && newer_observation == Err(MetricsError::Unavailable)
        && equal == Ok(false) && reused == Ok(true));
}

pub fn worker_reads_one_full_source_day_for_a_nonempty_projection() {
    let empty = worker_source_range(Range { from: 86_400, to: 86_400 });
    let partial = worker_source_range(Range { from: 86_400, to: 90_000 });
    assert(empty.is_none() && partial == Some(Range { from: 86_400, to: 172_800 })); // checks worker_source_range_rule as worker_source_range with allocation_bucket_worker_client::worker_reads_one_full_source_day_for_a_nonempty_projection in allocation_bucket_worker_boundary::maintenance_switch_and_empty_window_keep_the_worker_idle
}

pub fn worker_count_keeps_preceding_and_current_rows() {
    let sum = worker_count_rows(75, 25);
    assert(sum == 100); // checks worker_count_rows_rule as worker_count_rows with allocation_bucket_worker_client::worker_count_keeps_preceding_and_current_rows in allocation_bucket_worker_boundary::worker_retains_the_exact_page_and_stops_at_oldest_day
}

}
