use super::*;

#[tokio::test(start_paused = true)]
async fn runtime_policy_toggles_hold_reporting_without_changing_protection() {
    use cma_runtime_policy::{RuntimeSwitchKey::SandboxBindingHoldMetrics, Scope, SnapshotCell};
    use metrics::{
        Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
    };
    use metrics_exporter_prometheus::PrometheusRecorder;
    use std::{cell::Cell, sync::Arc};

    struct FlipOnReport<'a> {
        recorder: PrometheusRecorder,
        flip: &'a dyn Fn(i64, bool),
        next: Cell<Option<(i64, bool)>>,
    }
    impl Recorder for FlipOnReport<'_> {
        fn describe_counter(&self, key: KeyName, unit: Option<Unit>, desc: SharedString) {
            self.recorder.describe_counter(key, unit, desc);
        }
        fn describe_gauge(&self, key: KeyName, unit: Option<Unit>, desc: SharedString) {
            self.recorder.describe_gauge(key, unit, desc);
        }
        fn describe_histogram(&self, key: KeyName, unit: Option<Unit>, desc: SharedString) {
            self.recorder.describe_histogram(key, unit, desc);
        }
        fn register_counter(&self, key: &Key, metadata: &Metadata<'_>) -> Counter {
            self.recorder.register_counter(key, metadata)
        }
        fn register_gauge(&self, key: &Key, metadata: &Metadata<'_>) -> Gauge {
            // The report has captured its policy by the time it emits availability.
            let pending = (key.name() == "cma_sandbox_binding_holds_metrics_available")
                .then(|| self.next.take())
                .flatten();
            if let Some((revision, enabled)) = pending {
                (self.flip)(revision, enabled);
            }
            self.recorder.register_gauge(key, metadata)
        }
        fn register_histogram(&self, key: &Key, metadata: &Metadata<'_>) -> Histogram {
            self.recorder.register_histogram(key, metadata)
        }
    }

    let policy = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let epoch = uuid::Uuid::new_v4();
    let flip = |revision, enabled| {
        crate::runtime_policy::install_test_policy(
            &policy,
            epoch,
            revision,
            [(SandboxBindingHoldMetrics, enabled)],
        );
    };
    let recorder = FlipOnReport {
        recorder: metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder(),
        flip: &flip,
        next: Cell::new(None),
    };
    let handle = recorder.recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let (store, reconciler) = setup(1, Duration::ZERO).await;
    let reconciler = reconciler.with_runtime_policy(policy.clone());
    let id = SandboxId("sbx_000".into());
    store.fail("get", "sbx_000", Failure::Unavailable);
    flip(1, false);
    let mut expected_reads = vec![("get", id.as_str())];
    for (index, (enabled, next)) in [
        (false, Some((2, true))),
        (true, Some((3, false))),
        (false, None),
    ]
    .into_iter()
    .enumerate()
    {
        recorder.next.set(next);
        complete(&reconciler).await;
        assert!(recorder.next.get().is_none());
        assert!(reconciler.binding_is_held(&id));
        // A binding retry would read before the maintenance candidate scan.
        // Manual update reconciliation independently reads the row after it.
        expected_reads.extend([("candidates", "start"), ("get", id.as_str())]);
        {
            let calls = store.calls.lock().unwrap();
            let reads: Vec<_> = calls
                .iter()
                .filter(|(phase, _)| matches!(phase.as_str(), "get" | "candidates"))
                .map(|(phase, key)| (phase.as_str(), key.as_str()))
                .collect();
            assert_eq!(
                reads, expected_reads,
                "the hold must keep its retry deadline"
            );
        }
        let metrics = handle.render();
        let available = u8::from(enabled);
        assert!(
            metrics
                .lines()
                .any(|line| line
                    == format!("cma_sandbox_binding_holds_metrics_available {available}"))
        );
        if index == 0 {
            assert!(!metrics.contains("cma_sandbox_binding_holds_local"));
        } else {
            assert!(metrics
                .lines()
                .any(|line| line == "cma_sandbox_binding_holds_local 1"));
        }
    }
    tokio::time::advance(Duration::from_secs(30)).await;
    complete(&reconciler).await;
    assert!(!reconciler.binding_is_held(&id));
    assert!(handle
        .render()
        .lines()
        .any(|line| line == "cma_sandbox_binding_holds_local 1"));
}
