use cma_sandbox_ops::reconciliation_telemetry::{Phase, Telemetry};
use metrics::{
    Counter, CounterFn, Gauge, Histogram, HistogramFn, Key, KeyName, Label, Metadata, Recorder,
    SharedString, Unit,
};
use serde_json::Value;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

impl Log {
    fn events(&self, message: &str) -> Vec<Value> {
        let bytes = self.0.lock().unwrap();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .map(|event| event["fields"].clone())
            .filter(|event| event["message"] == message)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Measurement {
    Count(Key, u64),
    Seconds(Key, f64),
}

#[derive(Default)]
struct Measurements(Arc<Mutex<Vec<Measurement>>>);

struct Handle(Key, Arc<Mutex<Vec<Measurement>>>);

impl CounterFn for Handle {
    fn increment(&self, value: u64) {
        self.1
            .lock()
            .unwrap()
            .push(Measurement::Count(self.0.clone(), value));
    }

    fn absolute(&self, _: u64) {
        panic!("sweep counters only increment");
    }
}

impl HistogramFn for Handle {
    fn record(&self, value: f64) {
        self.1
            .lock()
            .unwrap()
            .push(Measurement::Seconds(self.0.clone(), value));
    }
}

impl Recorder for Measurements {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        Counter::from_arc(Arc::new(Handle(key.clone(), self.0.clone())))
    }

    fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::noop()
    }

    fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::from_arc(Arc::new(Handle(key.clone(), self.0.clone())))
    }
}

#[test]
fn starts_once_and_completes_only_on_exact_reason() {
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(log.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let mut telemetry = Telemetry::default();
        telemetry.attempt().finish("complete ");
        telemetry.attempt().finish("complete");
    });
    assert_eq!(log.events("sandbox maintenance sweep started").len(), 1);
    let attempts = log.events("sandbox maintenance attempt completed");
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["attempt"], 1);
    assert_eq!(attempts[0]["reason"], "complete ");
    assert_eq!(attempts[1]["attempt"], 2);
    let sweeps = log.events("sandbox maintenance sweep completed");
    assert_eq!(sweeps.len(), 1);
    assert_eq!(sweeps[0]["attempts"], 2);
}

#[tokio::test(start_paused = true)]
async fn records_completed_and_cancelled_phase_samples_once() {
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(log.clone())
        .finish();
    let _logs = tracing::subscriber::set_default(subscriber);
    let recorder = Measurements::default();
    let _metrics = metrics::set_default_local_recorder(&recorder);
    let mut telemetry = Telemetry::default();
    {
        let mut attempt = telemetry.attempt();
        for (phase, ms, items) in [
            (Phase::Candidates, 2, 3),
            (Phase::Authority, 3, 5),
            (Phase::Authority, 5, 7),
            (Phase::OrphanInventory, 11, 11),
            (Phase::PlatformSpend, 13, 13),
            (Phase::Complete, 17, 17),
        ] {
            attempt.start(phase);
            tokio::time::advance(Duration::from_millis(ms)).await;
            attempt.record(items);
            attempt.record(1_000);
        }
        attempt.start(Phase::HomeInventory);
        tokio::time::advance(Duration::from_millis(19)).await;
    }
    telemetry.attempt();

    let phases = log.events("sandbox maintenance phase progress");
    let progress: Vec<_> = phases
        .iter()
        .map(|event| {
            (
                event["phase"].as_str().unwrap(),
                event["operations"].as_u64().unwrap(),
                event["items_processed"].as_u64().unwrap(),
                event["elapsed_ms"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        progress,
        [
            ("authority", 2, 12, 8),
            ("orphan_inventory", 1, 11, 11),
            ("home_inventory", 1, 0, 19),
            ("maintenance_candidates", 1, 3, 2),
        ]
    );
    let attempts = log.events("sandbox maintenance attempt completed");
    assert_eq!(attempts[0]["items_processed"], 56);
    assert_eq!(attempts[0]["reason"], "cancelled");
    assert_eq!(attempts[0]["phase"], "home_inventory");
    assert_eq!(attempts[1]["items_processed"], 0);
    assert!(log.events("sandbox maintenance sweep completed").is_empty());
    let sweep = |scope| {
        Key::from_parts(
            "cma_reconciliation_sweeps_total",
            vec![
                Label::new("scope", scope),
                Label::new("outcome", "cancelled"),
            ],
        )
    };
    let rows = |scope| {
        Key::from_parts(
            "cma_reconciliation_rows_total",
            vec![Label::new("scope", scope)],
        )
    };
    let seconds = |scope| {
        Key::from_parts(
            "cma_reconciliation_sweep_seconds",
            vec![
                Label::new("scope", scope),
                Label::new("outcome", "cancelled"),
            ],
        )
    };
    assert_eq!(
        *recorder.0.lock().unwrap(),
        [
            Measurement::Count(sweep("shard"), 1),
            Measurement::Count(rows("shard"), 15),
            Measurement::Seconds(seconds("shard"), Duration::from_millis(10).as_secs_f64()),
            Measurement::Count(sweep("global"), 1),
            Measurement::Count(rows("global"), 11),
            Measurement::Seconds(seconds("global"), Duration::from_millis(30).as_secs_f64()),
        ]
    );
}
