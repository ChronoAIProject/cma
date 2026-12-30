use std::time::Duration;

use cma_agent_manager::startup_timing::{observe, record_progress, tracking_progress, Progress};
use futures_util::FutureExt;

#[tokio::test(start_paused = true)]
async fn progress_scope_extends_only_its_own_deadline() {
    let progress = Progress::new();
    assert!(!tracking_progress());
    let stalled = progress.stalled(Duration::from_secs(3));
    tokio::pin!(stalled);
    progress
        .scope(async {
            assert!(tracking_progress());
            tokio::time::advance(Duration::from_secs(2)).await;
            assert!(stalled.as_mut().now_or_never().is_none());
            record_progress();
            tokio::time::advance(Duration::from_secs(1)).await;
            assert!(stalled.as_mut().now_or_never().is_none());
            tokio::time::advance(Duration::from_secs(2)).await;
            assert_eq!(stalled.as_mut().now_or_never(), Some(()));
        })
        .await;
    assert!(!tracking_progress());
}

#[tokio::test]
async fn observations_keep_results_and_count_only_success() {
    let success = observe("bindings", async { Ok::<_, &str>(34) }, |count| {
        assert_eq!(*count, 34);
        Some(*count)
    })
    .await;
    assert_eq!(success, Ok(34));
    let refused = observe("bindings", async { Err::<usize, _>("unavailable") }, |_| {
        panic!("a failure has no item count");
    })
    .await;
    assert_eq!(refused, Err("unavailable"));
}
