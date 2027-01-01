use std::sync::{Arc, Mutex};

use cma_sandbox_ops::outbox_metrics::{invalidate, publish, settled, OutboxInventory};
use layer2_core::{CompensationDebtKind, OutboxStatus};
use metrics::{
    Counter, Gauge, GaugeFn, Histogram, HistogramFn, Key, KeyName, Metadata, Recorder,
    SharedString, Unit,
};

#[derive(Clone, Default)]
pub(super) struct Recording(pub(super) Arc<Mutex<Vec<(Key, f64)>>>);

struct Sample(Recording, Key);

impl GaugeFn for Sample {
    fn increment(&self, _: f64) {
        panic!("expected an absolute inventory sample");
    }

    fn decrement(&self, _: f64) {
        panic!("expected an absolute inventory sample");
    }

    fn set(&self, value: f64) {
        self.0 .0.lock().unwrap().push((self.1.clone(), value));
    }
}

impl HistogramFn for Sample {
    fn record(&self, value: f64) {
        self.set(value);
    }
}

impl Recorder for Recording {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, _: &Key, _: &Metadata<'_>) -> Counter {
        Counter::noop()
    }

    fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::from_arc(Arc::new(Sample(self.clone(), key.clone())))
    }

    fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::from_arc(Arc::new(Sample(self.clone(), key.clone())))
    }
}

#[test]
fn d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold() {
    let kind = CompensationDebtKind::CredentialRevoke;
    let rows = [
        OutboxInventory {
            kind,
            status: OutboxStatus::Pending,
            count: 3,
            oldest_created_at_ms: 10_000,
        },
        OutboxInventory {
            kind,
            status: OutboxStatus::Pending,
            count: 99,
            oldest_created_at_ms: 0,
        },
        OutboxInventory {
            kind,
            status: OutboxStatus::Settled,
            count: 99,
            oldest_created_at_ms: 0,
        },
    ];
    let recorded = Recording::default();
    metrics::with_local_recorder(&recorded, || {
        publish(&rows, 310_000, 315_000);
        settled(kind, std::time::Duration::from_millis(250));
        invalidate();
    });
    let calls = recorded.0.lock().unwrap();
    let deadline = "cma_outbox_inventory_valid_until_timestamp_seconds";
    let deadline_values: Vec<_> = calls
        .iter()
        .filter(|(key, _)| key.name() == deadline)
        .map(|(_, value)| *value)
        .collect();
    assert_eq!(deadline_values, [0.0, 315.0, 0.0, 0.0]);
    assert_eq!(calls.first().unwrap().0.name(), deadline);
    assert_eq!(calls.last().unwrap().0.name(), deadline);

    assert_eq!(
        calls
            .iter()
            .filter(|(key, _)| key.name() == "cma_outbox_unsettled_total")
            .count(),
        24
    );
    assert!(calls
        .iter()
        .all(|(key, _)| key.labels().all(|label| label.value() != "settled")));
    for (name, value) in [
        ("cma_outbox_pending_count", 3.0),
        ("cma_outbox_oldest_age_seconds", 300.0),
        ("cma_outbox_settlement_duration_seconds", 0.25),
    ] {
        assert!(calls.iter().any(|(key, actual)| key.name() == name
            && key
                .labels()
                .any(|label| label.key() == "kind" && label.value() == "credential_revoke")
            && *actual == value));
    }
}
