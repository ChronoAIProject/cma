#![cfg(feature = "reporting")]

use cma_usage::{
    allocation_bucket_schema_plan::Lane,
    allocation_bucket_worker_rules::*,
    sandbox_metrics::{MetricsError, Range},
};

#[test]
fn maintenance_switch_and_empty_window_keep_the_worker_idle() {
    assert!(matches!(worker_start(false), WorkerStart::LeaveIdle));
    assert!(matches!(worker_start(true), WorkerStart::CheckCircuit));
    assert_eq!(
        worker_source_range(Range {
            from: 86_400,
            to: 86_400
        }),
        None
    );
    assert_eq!(
        worker_source_range(Range {
            from: 86_400,
            to: 90_000
        }),
        Some(Range {
            from: 86_400,
            to: 172_800
        })
    );
}

#[test]
fn worker_windows_and_restarts_preserve_exact_cutoffs() {
    let live = worker_window(Lane::Live, 3_463_201);
    let backfill = worker_window(Lane::Backfill, 3_463_201);
    assert_eq!(live.oldest_day, 864_000);
    assert_eq!(
        live.newest,
        Range {
            from: 3_456_000,
            to: 3_463_200
        }
    );
    assert_eq!(
        backfill.newest,
        Range {
            from: 3_369_600,
            to: 3_456_000
        }
    );
    let saved = |after, complete| SavedProgress {
        range: Range {
            from: 3_369_600,
            to: 3_373_200,
        },
        after,
        complete,
    };
    let max = "é".repeat(128);
    let over = "é".repeat(129);
    assert!(matches!(
        worker_progress(Lane::Live, &live, Some(saved(None, false))),
        Ok(false)
    ));
    assert!(matches!(
        worker_progress(
            Lane::Backfill,
            &backfill,
            Some(saved(Some(max.as_bytes()), false))
        ),
        Ok(true)
    ));
    assert!(matches!(
        worker_progress(
            Lane::Backfill,
            &backfill,
            Some(saved(Some(over.as_bytes()), true))
        ),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        worker_progress(Lane::Backfill, &backfill, Some(saved(Some(b""), false))),
        Err(MetricsError::Unavailable)
    ));
}

#[test]
fn worker_retains_the_exact_page_and_stops_at_oldest_day() {
    assert_eq!(worker_page_limit(4), (5, 5));
    let seek = worker_state_seek(Some("last"));
    assert_eq!(
        (seek.after, seek.field, seek.exclusive, seek.ascending),
        (Some("last"), "_id", "$gt", 1)
    );
    assert!(matches!(
        worker_page(4, 5, false),
        (4, WorkerPageEnd::Lookahead)
    ));
    assert!(matches!(
        worker_page(4, 4, false),
        (4, WorkerPageEnd::Exhausted)
    ));
    assert!(matches!(
        worker_page(4, 0, false),
        (0, WorkerPageEnd::FirstEmpty)
    ));
    assert!(matches!(
        worker_page(4, 0, true),
        (0, WorkerPageEnd::Exhausted)
    ));
    assert!(matches!(
        worker_advance(Lane::Backfill, 172_800, 86_400, WorkerPageEnd::FirstEmpty),
        WorkerAdvance::Complete
    ));
    assert!(matches!(
        worker_advance(Lane::Backfill, 86_400, 86_400, WorkerPageEnd::Exhausted),
        WorkerAdvance::Complete
    ));
    assert!(matches!(
        worker_advance(Lane::Backfill, 172_800, 86_400, WorkerPageEnd::Exhausted),
        WorkerAdvance::PriorDay(Range {
            from: 86_400,
            to: 172_800
        })
    ));
    assert_eq!(worker_count_rows(75, 25), 100);
}

#[test]
fn worker_retries_only_busy_and_never_uses_incompatible_cache() {
    assert_eq!(worker_retry(4, &MetricsError::Busy), Some(2));
    assert_eq!(worker_retry(2, &MetricsError::Busy), Some(1));
    assert_eq!(worker_retry(1, &MetricsError::Busy), None);
    assert_eq!(worker_retry(4, &MetricsError::Unavailable), None);
    assert!(matches!(
        worker_check_boundary(Ok(true), Some(3), 21, 21),
        Ok(true)
    ));
    assert!(matches!(
        worker_check_boundary(Ok(true), Some(2), 22, 21),
        Ok(false)
    ));
    assert!(matches!(
        worker_check_boundary(Ok(true), Some(3), 20, 21),
        Ok(false)
    ));
    assert!(matches!(
        worker_check_boundary(Err(MetricsError::Busy), Some(3), 22, 21),
        Err(MetricsError::Busy)
    ));
    assert!(matches!(
        worker_cache(None, (8, 16), (7, 18)),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        worker_cache(Some(false), (6, 19), (7, 18)),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(worker_cache(None, (7, 18), (7, 18)), Ok(false)));
    assert!(matches!(
        worker_cache(Some(true), (8, 19), (7, 18)),
        Ok(true)
    ));
}
