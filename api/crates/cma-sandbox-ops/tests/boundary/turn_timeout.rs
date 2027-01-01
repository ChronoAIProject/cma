use cma_sandbox_ops::reconciliation_direct_attempt_rules::DirectStoreFailure;
use cma_sandbox_ops::worker::turn_timeout_rules::{
    turn_timeout_attempt_outcome, turn_timeout_candidate, turn_timeout_overdue_ms,
    turn_timeout_page_complete,
};

#[test]
fn turn_timeout_candidate_rule() {
    let policy = String::from("original command");
    assert!(turn_timeout_candidate(None::<(&String, bool, i64)>, 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, false, 21)), 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, true, 20)), 21).is_none());
    let selected = turn_timeout_candidate(Some((&policy, true, 21)), 21).unwrap();
    assert!(std::ptr::eq(selected, &policy));
}

#[test]
fn turn_timeout_page_complete_rule() {
    assert!(turn_timeout_page_complete(0, 32));
    assert!(turn_timeout_page_complete(31, 32));
    assert!(!turn_timeout_page_complete(32, 32));
    assert!(!turn_timeout_page_complete(33, 32));
}

#[test]
fn turn_timeout_overdue_ms_rule() {
    assert_eq!(turn_timeout_overdue_ms(15, 15), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MIN, i64::MAX), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MAX, i64::MIN), i64::MAX);
    assert_eq!(turn_timeout_overdue_ms(15, -3), 18);
}

#[test]
fn turn_timeout_attempt_outcome_rule() {
    use DirectStoreFailure::{Conflict, Missing, Other, Unavailable};

    assert_eq!(turn_timeout_attempt_outcome(None), Some("attempt_deadline"));
    assert_eq!(turn_timeout_attempt_outcome(Some(Ok(()))), None);
    assert_eq!(
        turn_timeout_attempt_outcome(Some(Err(Conflict))),
        Some("changed")
    );
    for error in [Missing, Other, Unavailable] {
        assert_eq!(
            turn_timeout_attempt_outcome(Some(Err(error))),
            Some("terminal_unconfirmed")
        );
    }
}

#[tokio::test]
async fn sweep_retains_full_page_and_clears_short_page() {
    use cma_sandbox_ops::worker::turn_timeout_sweep::{
        settle_candidate, Candidate, TurnTimeoutSweep,
    };
    use layer2_core::{sandbox::store::InMemorySandboxStore, AgentId};

    let store = InMemorySandboxStore::default();
    let mut sweep = TurnTimeoutSweep::default();
    let row = |id: &str, deadline_at_ms| Candidate {
        id: AgentId(id.into()),
        deadline_at_ms,
    };
    let full_page = vec![row("first", 7), row("second", 9)];
    assert!(!sweep.run(&store, None, full_page, 2, 10).await);
    let after = sweep.after().unwrap();
    assert_eq!(after.id.as_str(), "second");
    assert_eq!(after.deadline_at_ms, 9);
    assert!(settle_candidate(&store, after).await.is_ok());

    assert!(sweep.run(&store, None, vec![row("third", 11)], 2, 12).await);
    assert!(sweep.after().is_none());
}

#[tokio::test(start_paused = true)]
async fn dispatch_runs_immediately_and_ticks_until_shutdown() {
    use cma_sandbox_ops::worker::{
        turn_timeout_dispatch::run_ticks, turn_timeout_rules::turn_timeout_schedule,
    };
    use std::{sync::Mutex, time::Duration};
    use tokio::{sync::watch, time::Instant};

    let schedule = turn_timeout_schedule();
    assert_eq!(
        (
            schedule.interval_secs,
            schedule.sweep_budget_secs,
            schedule.activity_wait_secs
        ),
        (2, 5, 7),
    );
    let (signal, shutdown) = watch::channel(false);
    let started = Instant::now();
    let waits = Mutex::new(Vec::new());
    let mut state = (signal, Vec::new(), started);
    run_ticks(
        &mut state,
        shutdown,
        |delay| waits.lock().unwrap().push(delay),
        |(signal, scans, started)| {
            Box::pin(async move {
                scans.push(started.elapsed());
                if scans.len() == 3 {
                    signal.send(true).unwrap();
                }
            })
        },
    )
    .await;
    assert_eq!(
        state.1,
        [
            Duration::ZERO,
            Duration::from_secs(2),
            Duration::from_secs(4)
        ]
    );
    assert_eq!(waits.into_inner().unwrap(), [Duration::from_secs(7); 4]);
}

#[test]
fn scan_refusal_uses_the_original_result() {
    use cma_sandbox_ops::worker::turn_timeout_dispatch::report_scan;
    use cma_sandbox_ops::worker::turn_timeout_rules::turn_timeout_scan_unavailable;
    use metrics::{
        Counter, CounterFn, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
    };
    use std::{
        future::ready,
        sync::{Arc, Mutex},
    };

    assert!(turn_timeout_scan_unavailable(Err("unavailable")));
    assert!(!turn_timeout_scan_unavailable(Ok::<_, &str>(None)));
    assert!(!turn_timeout_scan_unavailable(Ok::<_, &str>(Some(false))));
    assert!(!turn_timeout_scan_unavailable(Ok::<_, &str>(Some(true))));

    #[derive(Default)]
    struct Observed(Arc<Mutex<Vec<(Key, u64)>>>);

    struct Sample(Key, Arc<Mutex<Vec<(Key, u64)>>>);

    impl CounterFn for Sample {
        fn increment(&self, value: u64) {
            self.1.lock().unwrap().push((self.0.clone(), value));
        }

        fn absolute(&self, _: u64) {
            panic!("scan reporting increments the counter");
        }
    }

    impl Recorder for Observed {
        fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
        fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

        fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
            Counter::from_arc(Arc::new(Sample(key.clone(), self.0.clone())))
        }

        fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
            Gauge::noop()
        }

        fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
            Histogram::noop()
        }
    }

    let observed = Observed::default();
    metrics::with_local_recorder(&observed, || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                for result in [
                    Ok(None),
                    Ok(Some(false)),
                    Ok(Some(true)),
                    Err("unavailable"),
                ] {
                    report_scan(ready(result)).await;
                }
            });
    });
    let expected = Key::from_parts(
        "cma_turn_policy_reconciliation_total",
        &[("outcome", "scan_unavailable")],
    );
    assert_eq!(*observed.0.lock().unwrap(), [(expected, 1)]);
}
