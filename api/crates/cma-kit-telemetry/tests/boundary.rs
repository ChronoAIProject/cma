use std::{
    cell::RefCell,
    panic::catch_unwind,
    time::{SystemTime, UNIX_EPOCH},
};

use cma_kit_telemetry::{
    sample, timestamp,
    worker::{completed, initialize, Worker},
};
use metrics::{
    Counter, Gauge, Histogram, Key, KeyName, Level, Metadata, Recorder, SharedString, Unit,
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusRecorder};

#[path = "diagnostic_context/support.rs"]
mod diagnostic_context_support;
#[path = "boundary/diagnostic_labels.rs"]
mod diagnostic_labels;
#[path = "boundary/sampling.rs"]
mod sampling;
#[path = "boundary/worker_lifecycle.rs"]
mod worker_lifecycle;

fn gauge_value(rendered: &str, key: &str) -> Option<f64> {
    rendered.lines().find_map(|line| {
        line.strip_prefix(key)
            .and_then(|suffix| suffix.strip_prefix(' '))
            .map(|value| value.parse().unwrap())
    })
}

fn unix_seconds(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
}

#[test]
fn sampling_records_fractional_unix_time() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();

    // Avoid an integer-second boundary so truncation fails the same lower bound.
    let mut before = SystemTime::now();
    if before.duration_since(UNIX_EPOCH).unwrap().subsec_millis() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        before = SystemTime::now();
    }
    let direct = timestamp();
    metrics::with_local_recorder(&recorder, sample);
    let after = SystemTime::now();
    let reported = gauge_value(&handle.render(), "cma_telemetry_sample_timestamp_seconds").unwrap();

    assert!((unix_seconds(before)..=unix_seconds(after)).contains(&direct));
    assert!((unix_seconds(before)..=unix_seconds(after)).contains(&reported));
}

#[test]
fn worker_shutdown_clears_queue_and_keeps_heartbeat() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let value = |key| gauge_value(&handle.render(), key);

    metrics::with_local_recorder(&recorder, || {
        const ALIVE: &str = "cma_worker_alive{worker=\"observer\"}";
        const QUEUED: &str = "cma_worker_local_queued{worker=\"observer\"}";
        const ACTIVE: &str = "cma_worker_local_active{worker=\"observer\"}";
        const HEARTBEAT: &str = "cma_worker_heartbeat_timestamp_seconds{worker=\"observer\"}";

        let before = SystemTime::now();
        let first = Worker::start("observer");
        assert_eq!(value(ALIVE), Some(1.));
        let initial = value(HEARTBEAT).unwrap();
        assert!((unix_seconds(before)..=unix_seconds(SystemTime::now())).contains(&initial));
        let second = Worker::start("observer");
        assert_eq!(value(ALIVE), Some(2.));
        first.queue(7, 3);
        assert_eq!(value(QUEUED), Some(7.));
        assert_eq!(value(ACTIVE), Some(3.));
        let before_tick = SystemTime::now();
        first.heartbeat();
        let last = value(HEARTBEAT).unwrap();
        assert!((unix_seconds(before_tick)..=unix_seconds(SystemTime::now())).contains(&last));
        drop(first);
        assert_eq!(value(ALIVE), Some(1.));
        assert_eq!(value(QUEUED), Some(0.));
        assert_eq!(value(ACTIVE), Some(0.));
        assert_eq!(value(HEARTBEAT), Some(last));

        second.queue(6, 2);
        let failure = catch_unwind(|| {
            let _guard = second;
            panic!("scheduler stopped");
        });
        assert!(failure.is_err());
        assert_eq!(value(ALIVE), Some(0.));
        assert_eq!(value(QUEUED), Some(0.));
        assert_eq!(value(ACTIVE), Some(0.));
        assert_eq!(value(HEARTBEAT), Some(last));
    });
}

#[test]
fn worker_observations_preserve_distinct_labels() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let value = |metric: &str, worker: &str| {
        let key = format!("{metric}{{worker=\"{worker}\"}}");
        gauge_value(&handle.render(), &key)
    };

    metrics::with_local_recorder(&recorder, || {
        const ALIVE: &str = "cma_worker_alive";
        const QUEUED: &str = "cma_worker_local_queued";
        const ACTIVE: &str = "cma_worker_local_active";
        const HEARTBEAT: &str = "cma_worker_heartbeat_timestamp_seconds";

        let first = Worker::start("First");
        let second = Worker::start(" second ");
        first.queue(7, 3);
        second.queue(5, 2);
        second.heartbeat();
        let second_heartbeat = value(HEARTBEAT, " second ").unwrap();
        let first_heartbeat = value(HEARTBEAT, "First").unwrap();

        assert_eq!(value(ALIVE, "First"), Some(1.));
        assert_eq!(value(ALIVE, " second "), Some(1.));
        assert_eq!(value(QUEUED, "First"), Some(7.));
        assert_eq!(value(ACTIVE, "First"), Some(3.));
        assert_eq!(value(QUEUED, " second "), Some(5.));
        assert_eq!(value(ACTIVE, " second "), Some(2.));

        drop(first);
        assert_eq!(value(ALIVE, "First"), Some(0.));
        assert_eq!(value(QUEUED, "First"), Some(0.));
        assert_eq!(value(ACTIVE, "First"), Some(0.));
        assert_eq!(value(HEARTBEAT, "First"), Some(first_heartbeat));
        assert_eq!(value(ALIVE, " second "), Some(1.));
        assert_eq!(value(QUEUED, " second "), Some(5.));
        assert_eq!(value(ACTIVE, " second "), Some(2.));
        assert_eq!(value(HEARTBEAT, " second "), Some(second_heartbeat));

        drop(second);
        assert_eq!(value(ALIVE, " second "), Some(0.));
        assert_eq!(value(QUEUED, " second "), Some(0.));
        assert_eq!(value(ACTIVE, " second "), Some(0.));
        assert_eq!(value(HEARTBEAT, " second "), Some(second_heartbeat));

        completed("First", " Read ", "ok");
        completed(" second ", " Read ", "error");
        completed(" second ", " Read ", "error");
        let snapshot = handle.render();
        let first_total =
            "cma_worker_operations_total{worker=\"First\",phase=\" Read \",outcome=\"ok\"}";
        let second_total =
            "cma_worker_operations_total{worker=\" second \",phase=\" Read \",outcome=\"error\"}";
        let first_success =
            "cma_worker_phase_success_timestamp_seconds{worker=\"First\",phase=\" Read \"}";
        let second_success =
            "cma_worker_phase_success_timestamp_seconds{worker=\" second \",phase=\" Read \"}";
        assert_eq!(gauge_value(&snapshot, first_total), Some(1.));
        assert_eq!(gauge_value(&snapshot, second_total), Some(2.));
        assert!(gauge_value(&snapshot, first_success).is_some());
        assert_eq!(gauge_value(&snapshot, second_success), None);
    });
}

#[test]
fn completion_counts_every_outcome_and_only_success_updates_phase() {
    let cases = [
        ("error", false),
        ("", false),
        ("OK", false),
        ("idle ", false),
        ("attempt", false),
        ("ok", true),
        ("idle", true),
        ("attempted", true),
    ];
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        for (outcome, success) in cases {
            completed("observer", "routed", outcome);
            let before = unix_seconds(SystemTime::now());
            completed("observer", outcome, outcome);
            let after = unix_seconds(SystemTime::now());
            completed("observer", "routed", outcome);
            let snapshot = handle.render();
            let phase_key = format!(
                "cma_worker_phase_success_timestamp_seconds{{worker=\"observer\",phase=\"{outcome}\"}}"
            );
            let counter_key = format!(
                "cma_worker_operations_total{{worker=\"observer\",phase=\"routed\",outcome=\"{outcome}\"}}"
            );
            assert_eq!(
                gauge_value(&snapshot, &counter_key),
                Some(2.),
                "{outcome:?}"
            );
            let reported = gauge_value(&snapshot, &phase_key);
            if success {
                let reported = reported.expect(outcome);
                assert!(
                    (before..=after).contains(&reported),
                    "phase success timestamp for {outcome:?}: {reported} outside {before}..={after}"
                );
            } else {
                assert_eq!(reported, None, "{outcome:?}");
            }
        }
        let before = handle.render();
        completed("observer", "routed", "error");
        let after = handle.render();
        let key =
            "cma_worker_phase_success_timestamp_seconds{worker=\"observer\",phase=\"routed\"}";
        assert_eq!(gauge_value(&before, key), gauge_value(&after, key));
        assert!(!after.contains("cma_worker_progress_timestamp_seconds"));
    });
}

struct MetricRegistrations {
    entries: RefCell<Vec<(String, String, String, Level)>>,
    recorder: PrometheusRecorder,
    before_gauge: RefCell<Vec<String>>,
    timestamp_registration_floors: Option<RefCell<Vec<f64>>>,
    fail_heartbeat: bool,
    fail_phase_success: bool,
}

impl Default for MetricRegistrations {
    fn default() -> Self {
        Self {
            entries: RefCell::default(),
            recorder: PrometheusBuilder::new().build_recorder(),
            before_gauge: RefCell::default(),
            timestamp_registration_floors: None,
            fail_heartbeat: false,
            fail_phase_success: false,
        }
    }
}

impl MetricRegistrations {
    fn register(&self, key: &Key, metadata: &Metadata<'_>) {
        self.entries.borrow_mut().push((
            key.name().to_owned(),
            metadata.target().to_owned(),
            metadata.module_path().unwrap().to_owned(),
            *metadata.level(),
        ));
    }
}

impl Recorder for MetricRegistrations {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, metadata: &Metadata<'_>) -> Counter {
        self.register(key, metadata);
        self.recorder.register_counter(key, metadata)
    }

    fn register_gauge(&self, key: &Key, metadata: &Metadata<'_>) -> Gauge {
        self.register(key, metadata);
        let is_phase_success = key.name() == "cma_worker_phase_success_timestamp_seconds";
        assert!(
            !(self.fail_phase_success && is_phase_success),
            "phase success registration failed"
        );
        if self.fail_heartbeat {
            self.before_gauge
                .borrow_mut()
                .push(self.recorder.handle().render());
            assert!(
                key.name() != "cma_worker_heartbeat_timestamp_seconds",
                "heartbeat registration failed"
            );
        }
        let gauge = self.recorder.register_gauge(key, metadata);
        let is_heartbeat = key.name() == "cma_worker_heartbeat_timestamp_seconds";
        if let Some(floors) = self
            .timestamp_registration_floors
            .as_ref()
            .filter(|_| is_heartbeat || is_phase_success)
        {
            // Separate a premature timestamp from registration at gauge precision.
            std::thread::sleep(std::time::Duration::from_millis(1));
            floors.borrow_mut().push(unix_seconds(SystemTime::now()));
        }
        gauge
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

#[test]
fn worker_initialization_records_supplied_workers_at_zero() {
    let recorder = MetricRegistrations::default();
    metrics::with_local_recorder(&recorder, || initialize(&["observer"]));
    let entries = recorder.entries.borrow();
    let actual: Vec<_> = entries
        .iter()
        .map(|(name, _, _, _)| name.as_str())
        .collect();
    assert_eq!(
        actual,
        [
            "cma_worker_alive",
            "cma_worker_execution_available",
            "cma_worker_restarts_total",
            "cma_worker_heartbeat_timestamp_seconds",
            "cma_worker_phase_success_timestamp_seconds",
            "cma_worker_phase_success_timestamp_seconds",
            "cma_worker_phase_success_timestamp_seconds",
        ]
    );
    assert!(entries.iter().all(|(_, target, module, level)| {
        target == "cma::telemetry::worker" && module == target && *level == Level::INFO
    }));
    let rendered = recorder.recorder.handle().render();
    for metric in [
        r#"cma_worker_alive{worker="observer"}"#,
        r#"cma_worker_execution_available{worker="observer"}"#,
        r#"cma_worker_restarts_total{worker="observer"}"#,
        r#"cma_worker_heartbeat_timestamp_seconds{worker="observer"}"#,
        r#"cma_worker_phase_success_timestamp_seconds{worker="observer",phase="discovery"}"#,
        r#"cma_worker_phase_success_timestamp_seconds{worker="observer",phase="execution"}"#,
        r#"cma_worker_phase_success_timestamp_seconds{worker="observer",phase="reconciliation"}"#,
    ] {
        assert_eq!(gauge_value(&rendered, metric), Some(0.), "{metric}");
    }
}

#[test]
fn metric_recorder_sees_the_original_metadata() {
    let recorder = MetricRegistrations::default();
    metrics::with_local_recorder(&recorder, || {
        sample();
        let worker = Worker::start("observer");
        worker.queue(7, 3);
        completed("observer", "scan", "idle");
        drop(worker);
    });
    let registered = recorder.entries.borrow();
    let actual: Vec<_> = registered
        .iter()
        .map(|(name, target, module, level)| {
            (name.as_str(), target.as_str(), module.as_str(), *level)
        })
        .collect();
    let worker = |name| {
        (
            name,
            "cma::telemetry::worker",
            "cma::telemetry::worker",
            Level::INFO,
        )
    };
    assert_eq!(
        actual,
        [
            (
                "cma_telemetry_sample_timestamp_seconds",
                "cma::telemetry",
                "cma::telemetry",
                Level::INFO
            ),
            worker("cma_worker_alive"),
            worker("cma_worker_heartbeat_timestamp_seconds"),
            worker("cma_worker_local_queued"),
            worker("cma_worker_local_active"),
            worker("cma_worker_operations_total"),
            worker("cma_worker_phase_success_timestamp_seconds"),
            worker("cma_worker_alive"),
            worker("cma_worker_local_queued"),
            worker("cma_worker_local_active"),
        ]
    );
}
