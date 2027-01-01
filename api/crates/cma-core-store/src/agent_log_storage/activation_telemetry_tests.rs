use super::{emit, record, Event};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing_subscriber::{layer::SubscriberExt, Layer, Registry};

#[derive(Default)]
struct Counter {
    outcome: String,
    metric: String,
    value: u64,
}

impl Visit for Counter {
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "outcome" => self.outcome = value.to_owned(),
            "metric" => self.metric = value.to_owned(),
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "value" {
            self.value = value;
        }
    }
}

#[derive(Clone, Default)]
struct Snapshots(Arc<Mutex<Vec<Counter>>>);

impl Layer<Registry> for Snapshots {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _: tracing_subscriber::layer::Context<'_, Registry>,
    ) {
        assert_eq!(
            event.metadata().target(),
            "cma::store::agent_log_integrity::fleet::telemetry"
        );
        assert!(event.is_root());
        let mut counter = Counter::default();
        event.record(&mut counter);
        self.0.lock().unwrap().push(counter);
    }
}

#[test]
fn an_activation_snapshot_is_emitted_only_after_a_change() {
    // These counters are process-wide. Only this unit test emits them in the library test binary.
    let snapshots = Snapshots::default();
    let _subscriber = tracing::subscriber::set_default(Registry::default().with(snapshots.clone()));
    emit();
    assert!(snapshots.0.lock().unwrap().is_empty());
    record(Event::Prepared);
    record(Event::Prepared);
    record(Event::WindowScanAvoided);
    emit();
    emit();
    {
        let entries = snapshots.0.lock().unwrap();
        let outcomes: Vec<_> = entries
            .iter()
            .map(|entry| (entry.outcome.as_str(), entry.value))
            .collect();
        assert_eq!(
            outcomes,
            [
                ("prepared", 2),
                ("reused", 0),
                ("preparation_failed", 0),
                ("preparation_busy", 0),
                ("fallback", 0),
                ("quarantined", 0),
                ("quarantine_written", 0),
                ("write_scan_avoided", 0),
                ("window_scan_avoided", 1),
            ]
        );
        assert!(entries
            .iter()
            .all(|entry| entry.metric == "cma_agent_log_activation_total"));
    }
    record(Event::Reused);
    emit();
    let entries = snapshots.0.lock().unwrap();
    assert_eq!(entries.len(), 18);
    assert_eq!(entries[9].value, 2);
    assert_eq!(entries[10].value, 1);
}
