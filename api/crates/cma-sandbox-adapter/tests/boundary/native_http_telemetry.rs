use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;
use cma_sandbox_adapter::{
    hosted_native_http_lane::NativeHttpLane, hosted_native_http_telemetry::*,
    hosted_native_http_telemetry_policy::pool_metric_role,
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Probe(Mutex<Vec<Event>>);
impl Observer for Probe {
    fn record(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

#[test]
fn pool_reports_real_counts_outcome_and_cancellation() {
    assert_eq!(pool_metric_role(true), "native");
    assert_eq!(pool_metric_role(false), "retained_provider");
    assert_eq!(Gauge::Slots.label(), "slots");
    assert_eq!(Gauge::Waiting.label(), "waiting");
    assert_eq!(Outcome::Reused.label(), "reused");
    assert_eq!(Outcome::Cancelled.label(), "cancelled");
    let probe = Arc::new(Probe::default());
    let pool = Pool::new(probe.clone(), 8, 2);
    let guard = pool.guard(Gauge::Slots);
    let mut checkout = pool.waiting(NativeHttpLane::Control);
    let busy = checkout.acquired();
    checkout.finish(Outcome::Fresh);
    drop(busy);
    drop(checkout);
    drop(pool.waiting(NativeHttpLane::Status));
    pool.refused(
        NativeHttpLane::Ownership,
        RuntimeWorkloadClass::Control,
        Refusal::Reserve,
    );
    drop(guard);
    drop(pool);
    let events = probe.0.lock().unwrap();
    for (gauge, initial) in [
        (Gauge::Pools, 1),
        (Gauge::Capacity, 8),
        (Gauge::Reserve, 2),
        (Gauge::Slots, 1),
        (Gauge::Waiting, 1),
        (Gauge::Busy, 1),
    ] {
        assert!(events.iter().any(|event| matches!(event, Event::Gauge(observed, delta) if *observed == gauge && *delta == initial)));
        assert_eq!(
            events
                .iter()
                .filter_map(|event| match event {
                    Event::Gauge(observed, delta) if *observed == gauge => Some(delta),
                    _ => None,
                })
                .sum::<i64>(),
            0
        );
    }
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Checkout(NativeHttpLane::Control, Outcome::Fresh, _)
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Checkout(NativeHttpLane::Status, Outcome::Cancelled, _)
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Refused(
            NativeHttpLane::Ownership,
            RuntimeWorkloadClass::Control,
            Refusal::Reserve
        )
    )));
    let _native_metrics = Pool::metrics(true, 8, 2);
    let _provider_metrics = Pool::metrics(false, 8, 2);
}

#[test]
fn all_lanes_preserve_original_borrow_rules() {
    use NativeHttpLane::*;
    for requested in [CloseAgent, Control, Ownership, Status] {
        for observed in [CloseAgent, Control, Ownership, Status] {
            for renewal in [false, true] {
                let expected = matches!(
                    (requested, observed),
                    (Control, Status) | (Status, Control) | (Ownership, Control | Status)
                ) || (!renewal
                    && matches!((requested, observed), (Control | Status, Ownership)));
                assert_eq!(
                    requested.can_borrow_idle_connection_from(observed, renewal),
                    expected
                );
            }
        }
    }
}
