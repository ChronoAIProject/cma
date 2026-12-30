use std::{
    future::{pending, Future},
    panic::{catch_unwind, AssertUnwindSafe},
    task::{Context, Waker},
    time::SystemTime,
};

use metrics_exporter_prometheus::PrometheusBuilder;

use super::{completed, gauge_value, unix_seconds, MetricRegistrations, Worker};

const ALIVE: &str = "cma_worker_alive{worker=\" actor \"}";
const QUEUED: &str = "cma_worker_local_queued{worker=\" actor \"}";
const ACTIVE: &str = "cma_worker_local_active{worker=\" actor \"}";
const HEARTBEAT: &str = "cma_worker_heartbeat_timestamp_seconds{worker=\" actor \"}";

#[test]
fn worker_timestamps_are_read_after_gauge_registration() {
    const PHASE_SUCCESS: &str =
        "cma_worker_phase_success_timestamp_seconds{worker=\" actor \",phase=\"scan\"}";

    let recorder = MetricRegistrations {
        timestamp_registration_floors: Some(Default::default()),
        ..MetricRegistrations::default()
    };
    let handle = recorder.recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let _worker = Worker::start(" actor ");
        completed(" actor ", "scan", "idle");
    });
    let ceiling = unix_seconds(SystemTime::now());
    let snapshot = handle.render();
    let floors = recorder.timestamp_registration_floors.unwrap().into_inner();
    assert_eq!(floors.len(), 2);
    for (key, floor) in [HEARTBEAT, PHASE_SUCCESS].into_iter().zip(floors) {
        let value = gauge_value(&snapshot, key).unwrap();
        assert!(
            (floor..=ceiling).contains(&value),
            "{key}: {value} outside {floor}..={ceiling}"
        );
    }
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

fn assert_cancelled(snapshot: &str, last_heartbeat: f64) {
    assert_eq!(
        [ALIVE, QUEUED, ACTIVE, HEARTBEAT].map(|key| gauge_value(snapshot, key)),
        [Some(0.), Some(0.), Some(0.), Some(last_heartbeat)],
        "cancelled worker gauge readings"
    );
}

#[test]
fn worker_future_cancellation_clears_only_its_observations() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let other = Worker::start("other");
        other.queue(5, 2);
        let mut future = Box::pin(async {
            let worker = Worker::start(" actor ");
            worker.queue(7, 3);
            worker.heartbeat();
            pending::<()>().await;
            drop(worker);
        });
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        let before = handle.render();
        assert_eq!(gauge_value(&before, ALIVE), Some(1.));
        assert_eq!(gauge_value(&before, QUEUED), Some(7.));
        assert_eq!(gauge_value(&before, ACTIVE), Some(3.));
        let heartbeat = gauge_value(&before, HEARTBEAT).unwrap();

        drop(future);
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
#[should_panic(expected = "cancelled worker gauge readings")]
fn worker_cancellation_oracle_detects_stale_queue() {
    let snapshot = concat!(
        "cma_worker_alive{worker=\" actor \"} 0\n",
        "cma_worker_local_queued{worker=\" actor \"} 7\n",
        "cma_worker_local_active{worker=\" actor \"} 0\n",
        "cma_worker_heartbeat_timestamp_seconds{worker=\" actor \"} 31.5\n",
    );
    assert_cancelled(snapshot, 31.5);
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

#[test]
fn worker_writes_use_the_recorder_active_at_each_call() {
    let start_recorder = PrometheusBuilder::new().build_recorder();
    let update_recorder = PrometheusBuilder::new().build_recorder();
    let drop_recorder = PrometheusBuilder::new().build_recorder();
    let worker = metrics::with_local_recorder(&start_recorder, || Worker::start(" actor "));
    let started = start_recorder.handle().render();
    assert_eq!(gauge_value(&started, ALIVE), Some(1.));
    assert_eq!(gauge_value(&started, QUEUED), None);
    assert!(gauge_value(&started, HEARTBEAT).is_some());

    metrics::with_local_recorder(&update_recorder, || {
        worker.queue(7, 3);
        worker.heartbeat();
    });
    let still_started = start_recorder.handle().render();
    assert_eq!(gauge_value(&still_started, ALIVE), Some(1.));
    assert_eq!(gauge_value(&still_started, QUEUED), None);
    assert_eq!(gauge_value(&still_started, ACTIVE), None);
    assert_eq!(
        gauge_value(&still_started, HEARTBEAT),
        gauge_value(&started, HEARTBEAT)
    );
    let updated = update_recorder.handle().render();
    assert_eq!(gauge_value(&updated, QUEUED), Some(7.));
    assert_eq!(gauge_value(&updated, ACTIVE), Some(3.));
    assert_eq!(gauge_value(&updated, ALIVE), None);
    assert!(gauge_value(&updated, HEARTBEAT).is_some());

    metrics::with_local_recorder(&drop_recorder, || drop(worker));
    let dropped = drop_recorder.handle().render();
    assert_eq!(
        [ALIVE, QUEUED, ACTIVE, HEARTBEAT].map(|key| gauge_value(&dropped, key)),
        [Some(-1.), Some(0.), Some(0.), None]
    );
    let start_after_drop = start_recorder.handle().render();
    let update_after_drop = update_recorder.handle().render();
    for key in [ALIVE, QUEUED, ACTIVE, HEARTBEAT] {
        assert_eq!(
            gauge_value(&start_after_drop, key),
            gauge_value(&started, key)
        );
        assert_eq!(
            gauge_value(&update_after_drop, key),
            gauge_value(&updated, key)
        );
    }
}

#[cfg(target_pointer_width = "64")]
#[test]
fn worker_queue_rounds_large_counts_at_the_gauge_boundary() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let guard = Worker::start(" actor ");
        guard.queue(9_007_199_254_740_991, 9_007_199_254_740_992);
        let snapshot = handle.render();
        assert_eq!(gauge_value(&snapshot, QUEUED), Some(9_007_199_254_740_991.));
        assert_eq!(gauge_value(&snapshot, ACTIVE), Some(9_007_199_254_740_992.));
        guard.queue(9_007_199_254_740_993, usize::MAX);
        let snapshot = handle.render();
        assert_eq!(gauge_value(&snapshot, QUEUED), Some(9_007_199_254_740_992.));
        let two_to_64 = f64::from_bits(0x43f0_0000_0000_0000);
        assert_eq!(gauge_value(&snapshot, ACTIVE), Some(two_to_64));
        guard.queue(9_007_199_254_740_994, 0);
        let snapshot = handle.render();
        assert_eq!(gauge_value(&snapshot, QUEUED), Some(9_007_199_254_740_994.));
        assert_eq!(gauge_value(&snapshot, ACTIVE), Some(0.));
    });
}
