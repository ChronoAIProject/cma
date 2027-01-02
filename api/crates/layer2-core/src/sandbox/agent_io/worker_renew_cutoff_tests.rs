use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use super::super::*;
use super::renew_tests::{RenewOutcome, ScriptedHarness};
use super::*;

#[tokio::test(start_paused = true)]
async fn simultaneous_claim_loss_beats_a_ready_successful_runtime_attempt() {
    let origin = Instant::now();
    let harness = ScriptedHarness::new(
        Duration::ZERO,
        [RenewOutcome::Err(CommandLedgerError::StaleClaim)],
        RenewOutcome::Ok,
        Some(RENEW_INTERVAL),
    );
    let worker = AgentCommandWorker::new(harness.clone(), harness.clone(), "worker".into()).unwrap();
    let id = harness.command_id();
    let mut run = Box::pin(worker.run_one(&id));
    let mut context = Context::from_waker(Waker::noop());
    assert!(matches!(run.as_mut().poll(&mut context), Poll::Pending));

    // Both sleeps now expire at the same instant. Poll neither branch until both are ready.
    tokio::time::advance(RENEW_INTERVAL).await;
    run.await.unwrap();

    let state = harness.state.lock().unwrap();
    assert_eq!(state.renew_starts, vec![origin + RENEW_INTERVAL]);
    assert!(!state.completed);
    assert!(state.command.work.dispatch.is_none());
    assert_eq!((state.reconciles, state.releases), (0, 1));
    assert_eq!(*harness.dropped_at.lock().unwrap(), Some(origin + RENEW_INTERVAL));
}

#[tokio::test(start_paused = true)]
async fn delayed_positive_ack_polled_with_elapsed_timeout_after_cutoff_aborts_execution() {
    let t0 = Instant::now();
    // Old cutoff is 27s. A renewal started at 26s whose positive ack arrives at
    // 27s or 29.5s must NOT advance `abort_at` or allow execution to continue.
    let mut at_cutoff = LeaseWindow::from_started(t0);
    let original_abort = at_cutoff.abort_at;
    assert!(!at_cutoff.record_renewal(t0 + Duration::from_secs(26), t0 + Duration::from_secs(27)));
    assert_eq!(at_cutoff.abort_at, original_abort);

    let mut late_ack = LeaseWindow::from_started(t0);
    assert!(!late_ack.record_renewal(
        t0 + Duration::from_secs(26),
        t0 + Duration::from_millis(29_500),
    ));
    assert_eq!(late_ack.abort_at, original_abort);

    // End-to-end paused-time regression: fail renewals transiently at 10s..25s,
    // park the 26s attempt on `gate`, then make the positive acknowledgement
    // ready AND advance time past the 27s cutoff to 29.5s before polling
    // `run_one` again so Tokio polls BOTH the ready acknowledgement and elapsed
    // timeout together. Execution must abort, release the claim, and leave
    // normal fenced settlement in charge of reconciliation.
    let (tx, rx) = oneshot::channel();
    let mut outcomes = vec![RenewOutcome::Err(CommandLedgerError::Unavailable); 16];
    outcomes.push(RenewOutcome::Gate(Arc::new(Mutex::new(Some(rx)))));
    let harness = ScriptedHarness::new(
        Duration::ZERO,
        outcomes,
        RenewOutcome::Ok,
        Some(Duration::from_secs(60)),
    );
    let worker =
        AgentCommandWorker::new(harness.clone(), harness.clone(), "worker".into()).expect("worker");
    let command_id = harness.command_id();

    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut run: Pin<Box<dyn Future<Output = Result<(), CommandLedgerError>> + '_>> =
        Box::pin(worker.run_one(&command_id));

    assert!(matches!(run.as_mut().poll(&mut cx), Poll::Pending));
    for _ in 0..26 {
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(matches!(run.as_mut().poll(&mut cx), Poll::Pending));
    }
    assert_eq!(
        harness
            .state
            .lock()
            .unwrap()
            .renew_starts
            .last()
            .copied()
            .map(|t| t.saturating_duration_since(t0)),
        Some(Duration::from_secs(26))
    );

    // Ready positive ack + elapsed 1s timeout (27s cutoff -> 29.5s) polled together.
    tx.send(()).expect("parked 26s renewal awaits gate");
    tokio::time::advance(Duration::from_millis(3_500)).await;

    run.await.expect("run_one completes cleanly after abort");

    let dropped = harness
        .dropped_at
        .lock()
        .unwrap()
        .map(|t| t.saturating_duration_since(t0));
    assert_eq!(dropped, Some(Duration::from_millis(29_500)));

    let state = harness.state.lock().unwrap();
    assert!(
        !state.completed,
        "late positive ack polled after cutoff must not let execution continue"
    );
    assert_eq!(state.reconciles, 0);
    assert_eq!(state.releases, 1);
}
