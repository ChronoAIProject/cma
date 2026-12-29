use std::{
    cell::RefCell,
    future::{pending, Future},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Arc,
    task::{Context, Waker},
    time::{SystemTime, UNIX_EPOCH},
};

use layer2_core::diagnostic_context::DiagnosticContext;
use metrics::{
    Counter, Gauge, Histogram, Key, KeyName, Level, Metadata, Recorder, SharedString, Unit,
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusRecorder};

use crate::telemetry::{
    sample, timestamp,
    worker::{completed, Worker},
};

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
fn historical_telemetry_paths_share_the_kit_items() {
    use cma_kit_telemetry::worker;

    fn same<T>(_: T, _: T) {}

    same(sample, cma_kit_telemetry::sample);
    same(timestamp, cma_kit_telemetry::timestamp);
    same(completed, worker::completed);
    same(Worker::start, worker::Worker::start);
    same(Worker::heartbeat, worker::Worker::heartbeat);
    same(Worker::queue, worker::Worker::queue);

    let context = DiagnosticContext {
        route: "GET /records/{record}".into(),
        request_hash: "synthetic-request".into(),
        worker: "request",
        phase: "read",
    };
    let seen = context.sync_scope(DiagnosticContext::current);
    assert_same_context(&seen, &context);
}

fn assert_same_context(seen: &DiagnosticContext, expected: &DiagnosticContext) {
    assert!(Arc::ptr_eq(&seen.route, &expected.route));
    assert!(Arc::ptr_eq(&seen.request_hash, &expected.request_hash));
    assert_eq!(
        (seen.worker, seen.phase),
        (expected.worker, expected.phase)
    );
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
fn completed_worker_phase_records_the_current_unix_time() {
    const PHASE_SUCCESS: &str =
        "cma_worker_phase_success_timestamp_seconds{worker=\"observer\",phase=\"scan\"}";

    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let before = unix_seconds(SystemTime::now());
    metrics::with_local_recorder(&recorder, || completed("observer", "scan", "idle"));
    let after = unix_seconds(SystemTime::now());
    let reported = gauge_value(&handle.render(), PHASE_SUCCESS).unwrap();

    assert!(
        (before..=after).contains(&reported),
        "phase success timestamp {reported} outside {before}..={after}"
    );
}

#[test]
fn completion_keeps_the_count_when_phase_registration_panics() {
    const COUNT: &str =
        "cma_worker_operations_total{worker=\"observer\",phase=\"scan\",outcome=\"idle\"}";
    const PHASE_SUCCESS: &str =
        "cma_worker_phase_success_timestamp_seconds{worker=\"observer\",phase=\"scan\"}";

    let recorder = MetricRegistrations {
        fail_phase_success: true,
        ..MetricRegistrations::default()
    };
    let handle = recorder.recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let failure = catch_unwind(|| completed("observer", "scan", "idle")).unwrap_err();
        assert_eq!(
            failure.downcast_ref::<&str>(),
            Some(&"phase success registration failed")
        );
    });
    let snapshot = handle.render();
    assert_eq!(
        gauge_value(&snapshot, COUNT),
        Some(1.),
        "operation count before phase registration"
    );
    assert_eq!(gauge_value(&snapshot, PHASE_SUCCESS), None);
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

const ALIVE: &str = "cma_worker_alive{worker=\" actor \"}";
const QUEUED: &str = "cma_worker_local_queued{worker=\" actor \"}";
const ACTIVE: &str = "cma_worker_local_active{worker=\" actor \"}";
const HEARTBEAT: &str = "cma_worker_heartbeat_timestamp_seconds{worker=\" actor \"}";

fn assert_cancelled(snapshot: &str, last_heartbeat: f64) {
    assert_eq!(
        [ALIVE, QUEUED, ACTIVE, HEARTBEAT].map(|key| gauge_value(snapshot, key)),
        [Some(0.), Some(0.), Some(0.), Some(last_heartbeat)],
        "cancelled worker gauge readings"
    );
}

#[test]
fn worker_future_cancellation_clears_only_its_observations() {
    struct ObserveDrop<'a>(&'a RefCell<Option<DiagnosticContext>>);

    impl Drop for ObserveDrop<'_> {
        fn drop(&mut self) {
            self.0.replace(Some(DiagnosticContext::current()));
        }
    }

    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let other = Worker::start("other");
        other.queue(5, 2);
        let poller = DiagnosticContext::background("poller");
        let canceller = DiagnosticContext::background("canceller");
        let dropped_in = RefCell::new(None);
        let mut future = Box::pin(async {
            assert_same_context(&DiagnosticContext::current(), &poller);
            let _observe_drop = ObserveDrop(&dropped_in);
            let worker = Worker::start(" actor ");
            worker.queue(7, 3);
            worker.heartbeat();
            pending::<()>().await;
            drop(worker);
        });
        poller.sync_scope(|| {
            let mut cx = Context::from_waker(Waker::noop());
            assert!(future.as_mut().poll(&mut cx).is_pending());
        });
        assert!(dropped_in.borrow().is_none());
        let before = handle.render();
        assert_eq!(gauge_value(&before, ALIVE), Some(1.));
        assert_eq!(gauge_value(&before, QUEUED), Some(7.));
        assert_eq!(gauge_value(&before, ACTIVE), Some(3.));
        let heartbeat = gauge_value(&before, HEARTBEAT).unwrap();

        canceller.sync_scope(|| drop(future));
        assert_same_context(&dropped_in.into_inner().unwrap(), &canceller);
        let after = handle.render();
        assert_cancelled(&after, heartbeat);
        for (key, value) in [
            ("cma_worker_alive{worker=\"other\"}", 1.),
            ("cma_worker_local_queued{worker=\"other\"}", 5.),
            ("cma_worker_local_active{worker=\"other\"}", 2.),
        ] {
            assert_eq!(gauge_value(&after, key), Some(value), "{key}");
        }
        let other_heartbeat = "cma_worker_heartbeat_timestamp_seconds{worker=\"other\"}";
        assert_eq!(
            gauge_value(&after, other_heartbeat),
            gauge_value(&before, other_heartbeat)
        );
    });
}

#[test]
fn worker_start_unwinds_if_heartbeat_registration_panics() {
    let recorder = MetricRegistrations {
        fail_heartbeat: true,
        ..MetricRegistrations::default()
    };
    let handle = recorder.recorder.handle();
    let worker = metrics::with_local_recorder(&recorder.recorder, || {
        let worker = Worker::start(" actor ");
        worker.queue(7, 3);
        worker
    });
    let seeded = handle.render();
    let last_heartbeat = gauge_value(&seeded, HEARTBEAT).unwrap();

    metrics::with_local_recorder(&recorder, || {
        let Err(failure) = catch_unwind(AssertUnwindSafe(|| Worker::start(" actor "))) else {
            panic!("heartbeat registration must unwind");
        };
        assert_eq!(
            failure.downcast_ref::<&str>(),
            Some(&"heartbeat registration failed")
        );
    });
    let entries = recorder.entries.borrow();
    let names: Vec<_> = entries.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "cma_worker_alive",
            "cma_worker_heartbeat_timestamp_seconds",
            "cma_worker_alive",
            "cma_worker_local_queued",
            "cma_worker_local_active",
        ]
    );
    let readings = |snapshot: &str| [ALIVE, QUEUED, ACTIVE].map(|key| gauge_value(snapshot, key));
    let snapshots = recorder.before_gauge.borrow();
    let live: Vec<_> = snapshots
        .iter()
        .map(|snapshot| readings(snapshot))
        .collect();
    assert_eq!(
        live,
        [
            [1., 7., 3.],
            [2., 7., 3.],
            [2., 7., 3.],
            [1., 7., 3.],
            [1., 0., 3.]
        ]
        .map(|values| values.map(Some))
    );
    let after_failure = handle.render();
    assert_eq!(readings(&after_failure), [Some(1.), Some(0.), Some(0.)]);
    assert_eq!(gauge_value(&after_failure, HEARTBEAT), Some(last_heartbeat));
    metrics::with_local_recorder(&recorder.recorder, || drop(worker));
    assert_cancelled(&handle.render(), last_heartbeat);
}

struct MetricRegistrations {
    entries: RefCell<Vec<(String, String, String, Level)>>,
    recorder: PrometheusRecorder,
    before_gauge: RefCell<Vec<String>>,
    fail_heartbeat: bool,
    fail_phase_success: bool,
}

impl Default for MetricRegistrations {
    fn default() -> Self {
        Self {
            entries: RefCell::default(),
            recorder: PrometheusBuilder::new().build_recorder(),
            before_gauge: RefCell::default(),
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
        self.recorder.register_gauge(key, metadata)
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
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
