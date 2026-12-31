use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use std::time::Duration;

use super::*;
use cma_core_store::reconciliation_wait::wait_for_reconciliation_with_deadline;

#[tokio::test(start_paused = true)]
async fn reconciliation_deadline_detaches_instead_of_cancelling_driver_work() {
    let (release, blocked) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let completed = Arc::clone(&finished);
    let result = wait_for_reconciliation_with_deadline(
        "test reconciliation",
        Duration::from_secs(1),
        async move {
            let _ = blocked.await;
            completed.store(true, Ordering::SeqCst);
        },
    )
    .await;

    assert_eq!(
        result,
        Err("test reconciliation exceeded its 1 second deadline".into())
    );
    assert!(!finished.load(Ordering::SeqCst));
    release.send(()).unwrap();
    tokio::task::yield_now().await;
    assert!(finished.load(Ordering::SeqCst));
}

#[tokio::test]
async fn caller_cancellation_detaches_an_active_reconciliation() {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let (finished_tx, finished_rx) = tokio::sync::oneshot::channel::<()>();
    let caller = tokio::spawn(wait_for_reconciliation("cancelled caller", async move {
        started_tx.send(()).unwrap();
        let _ = release_rx.await;
        finished_tx.send(()).unwrap();
    }));

    started_rx.await.unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    release_tx.send(()).unwrap();
    finished_rx.await.unwrap();
}
