use std::{future::pending, time::Duration};

use cma_ops::{expiry_supervision, expiry_supervision_rules::*};
use tokio::{sync::oneshot, task::JoinSet};

#[test]
fn expiry_scheduler_keeps_one_child_and_timing() {
    let timing = expiry_supervision_timing();
    assert_eq!(
        (
            timing.tick_seconds,
            timing.drain_seconds,
            timing.burst_attempts
        ),
        (5, 3, 20)
    );
    let idle = expiry_pending_work(0);
    assert_eq!(
        (idle.spawn_child, idle.join_child, idle.phase),
        (true, false, "idle_scan")
    );
    for count in [1, 2, usize::MAX] {
        let running = expiry_pending_work(count);
        assert_eq!(
            (running.spawn_child, running.join_child, running.phase),
            (false, true, "reconciliation")
        );
    }
}

#[test]
fn expiry_shutdown_checks_signal_and_channel_closure() {
    assert!(!expiry_supervision_stop(Some(false)));
    assert!(expiry_supervision_stop(Some(true)));
    assert!(expiry_supervision_stop(None));
}

#[test]
fn expiry_reports_keep_inventory_failure_and_stop_on_idle() {
    let inventory_ok = expiry_supervision_report(ExpiryObservation::Inventory(Ok(())));
    assert!(
        inventory_ok.continue_burst
            && inventory_ok.metric.is_none()
            && inventory_ok.warning.is_none()
    );
    let inventory_failed = expiry_supervision_report(ExpiryObservation::Inventory(Err(())));
    assert!(inventory_failed.continue_burst);
    let metric = inventory_failed.metric.unwrap();
    assert_eq!(
        (metric.phase, metric.outcome),
        ("orphan_inventory", "error")
    );
    assert_eq!(
        inventory_failed.warning,
        Some("home backup orphan discovery remains incomplete; durable deletions continue")
    );
    for (result, expected_outcome, should_continue, expected_warning) in [
        (Ok(true), "attempted", true, None),
        (Ok(false), "idle", false, None),
        (
            Err(()),
            "error",
            false,
            Some("home backup expiry will retry with durable authority"),
        ),
    ] {
        let report = expiry_supervision_report(ExpiryObservation::Reconciliation(result));
        let metric = report.metric.unwrap();
        assert_eq!(
            (metric.phase, metric.outcome),
            ("execution", expected_outcome)
        );
        assert_eq!(report.continue_burst, should_continue);
        assert_eq!(report.warning, expected_warning);
    }
}

#[test]
fn expiry_child_warning_requires_abnormal_completion() {
    assert_eq!(expiry_child_warning::<u8>(None), None);
    assert_eq!(expiry_child_warning::<u8>(Some(Ok(()))), None);
    assert_eq!(
        expiry_child_warning(Some(Err(7u8))),
        Some("home backup expiry child terminated; durable authority is retained")
    );
}

#[tokio::test(start_paused = true)]
async fn expiry_drain_aborts_only_after_timeout() {
    assert!(!expiry_stop_children::<()>(Ok(())));
    assert!(expiry_stop_children(Err(())));

    let mut tasks = JoinSet::new();
    let (child_guard, mut child_aborted) = oneshot::channel::<()>();
    tasks.spawn(async move {
        pending::<()>().await;
        drop(child_guard);
    });
    let (draining, started) = oneshot::channel();
    let drain = tokio::spawn(async move {
        draining.send(()).unwrap();
        expiry_supervision::drain(&mut tasks).await;
        assert!(tasks.is_empty());
    });
    started.await.unwrap();
    tokio::time::advance(Duration::from_millis(2_999)).await;
    assert_eq!(
        child_aborted.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    );
    assert!(!drain.is_finished());
    tokio::time::advance(Duration::from_millis(1)).await;
    drain.await.unwrap();
    assert!(child_aborted.await.is_err());

    let mut completed_tasks = JoinSet::new();
    let (completed, completion) = oneshot::channel();
    completed_tasks.spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        completed.send(()).unwrap();
    });
    expiry_supervision::drain(&mut completed_tasks).await;
    assert!(completion.await.is_ok());
    assert!(completed_tasks.is_empty());
}
