use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use cma_usage::{
    now,
    pool::{
        pressure::{check_report_pressure, track_report_pressure, ReportPoolPressure},
        DB_DEADLINE,
    },
    report_pressure_rules::report_circuit_deadline,
    sandbox_metrics::MetricsError,
    REPORTING_HOLD_DEADLINE,
};

#[test]
fn checkout_streak_and_deadline_keep_original_priority() {
    let circuit = Arc::new(AtomicU64::new(0));
    let pressure = ReportPoolPressure::new(Arc::clone(&circuit));
    let start = Instant::now();
    let slow = Duration::from_millis(250) + Duration::from_nanos(1);
    let second = Duration::from_secs(1);
    let no_open = |_| panic!("checkout should leave the circuit closed");

    pressure.checkout(1, slow, false, start, no_open);
    pressure.checkout(1, slow, false, start + second, no_open);
    pressure.checkout(
        1,
        slow,
        false,
        start + 2 * second + Duration::from_nanos(1),
        no_open,
    );
    pressure.checkout(
        1,
        Duration::from_millis(250),
        false,
        start + 3 * second,
        no_open,
    );
    assert_eq!(circuit.load(Ordering::Relaxed), 0);

    pressure.checkout(1, slow, false, start + 4 * second, no_open);
    pressure.checkout(1, slow, false, start + 5 * second, no_open);
    pressure.checkout(1, slow, false, start + 6 * second, |event| {
        assert_eq!(event.operation, "checkout");
        assert_eq!(event.reason, "sustained_slow_checkout");
        assert_eq!(event.duration, slow);
        assert!(!event.failed);
        assert_eq!(circuit.load(Ordering::Relaxed), event.until);
    });
    assert!(circuit.load(Ordering::Relaxed) > now());
    let hard = DB_DEADLINE + Duration::from_nanos(1);
    pressure.checkout(1, hard, false, start + 6 * second, |event| {
        assert_eq!(event.reason, "checkout_deadline");
    });
    pressure.checkout(99, hard, true, start + 6 * second, |event| {
        assert_eq!(event.reason, "checkout_failed");
        assert!(event.failed);
    });
    pressure.returned(
        99,
        start + 15 * second,
        |_| panic!("failed checkout was tracked"),
        no_open,
    );
}

#[test]
fn returned_connections_use_the_real_map_bound_and_hold_deadline() {
    let pressure = ReportPoolPressure::new(Arc::new(AtomicU64::new(0)));
    let start = Instant::now();
    let no_open = |_| panic!("no circuit opening expected");
    let unexpected_hold = |_| panic!("no hold sample expected");
    for id in 0..=32 {
        pressure.checkout(id, Duration::ZERO, false, start, no_open);
    }
    let cutoff = start + REPORTING_HOLD_DEADLINE;
    let past_cutoff = cutoff + Duration::from_nanos(1);
    pressure.returned(32, past_cutoff, unexpected_hold, no_open);
    let events = RefCell::new(Vec::new());
    pressure.returned(
        0,
        cutoff,
        |elapsed| {
            assert_eq!(elapsed, REPORTING_HOLD_DEADLINE);
            events.borrow_mut().push("at cutoff");
        },
        no_open,
    );
    pressure.returned(0, past_cutoff, unexpected_hold, no_open);
    pressure.returned(
        31,
        past_cutoff,
        |elapsed| {
            assert_eq!(elapsed, REPORTING_HOLD_DEADLINE + Duration::from_nanos(1));
            events.borrow_mut().push("observed");
        },
        |event| {
            assert_eq!(event.operation, "connection_hold");
            assert_eq!(event.reason, "connection_hold_deadline");
            assert!(!event.failed);
            events.borrow_mut().push("published");
        },
    );
    assert_eq!(*events.borrow(), ["at cutoff", "observed", "published"]);
}

#[test]
fn publication_keeps_the_later_atomic_deadline_and_reports_the_exact_horizon() {
    assert_eq!(report_circuit_deadline(10), Some(40));
    assert_eq!(report_circuit_deadline(u64::MAX - 30), Some(u64::MAX));
    assert_eq!(report_circuit_deadline(u64::MAX - 29), None);

    let later = now() + 300;
    let circuit = Arc::new(AtomicU64::new(later));
    let pressure = ReportPoolPressure::new(Arc::clone(&circuit));
    pressure.checkout(1, Duration::ZERO, true, Instant::now(), |event| {
        assert_eq!(event.until, later);
        assert_eq!(circuit.load(Ordering::Relaxed), later);
    });
}

#[tokio::test]
async fn only_the_rejected_task_marks_pressure_and_recovers_at_the_cutoff() {
    let circuit = AtomicU64::new(30);
    let unrelated = tokio::spawn(track_report_pressure(async {
        tokio::task::yield_now().await;
        Err::<(), _>(MetricsError::Busy)
    }));
    let rejected = track_report_pressure(async {
        let result = check_report_pressure(&circuit, 29, || {});
        tokio::task::yield_now().await;
        result
    })
    .await;
    let recovered = track_report_pressure(async {
        check_report_pressure(&circuit, 30, || panic!("recovered read was rejected"))
    })
    .await;
    assert!(matches!(rejected, (Err(MetricsError::Busy), true)));
    assert!(matches!(
        unrelated.await.unwrap(),
        (Err(MetricsError::Busy), false)
    ));
    assert!(matches!(recovered, (Ok(()), false)));
}
