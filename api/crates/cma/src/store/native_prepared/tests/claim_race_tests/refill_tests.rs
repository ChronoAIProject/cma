use super::*;
use crate::store::admission_wake_test_support::CommitGate;
use crate::store::native_prepared::{PreparedCommit, PreparedConsumption, PreparedConsumptionSink};
use layer2_core::warm_pool::WarmPoolLane;

/// Every consumption the store hands to its PreparedBuffer sink.
#[derive(Default)]
struct Handoffs(std::sync::Mutex<Vec<PreparedConsumption>>);

impl PreparedConsumptionSink for Handoffs {
    fn committed(&self, consumption: PreparedConsumption) {
        self.0.lock().unwrap().push(consumption);
    }
}

impl Handoffs {
    fn connect(store: &MongoSandboxStore) -> Arc<Self> {
        let sink = Arc::new(Self::default());
        assert!(store.prepared_consumptions.connect(sink.clone()));
        sink
    }

    fn take(&self) -> Vec<PreparedConsumption> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_refill_wakes_only_after_consumption_commit() {
    let gate = Arc::new(CommitGate::default());
    let client = gate.client().await;
    let name = format!("cma_native_refill_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let ready = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "refill").await;
    let consumed = Handoffs::connect(&store);
    gate.arm();
    let writer = store.clone();
    let input = request.clone();
    let task = tokio::spawn(async move { admit_at(&writer, input, NOW).await });
    tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
        .await
        .unwrap();
    let premature = !consumed.take().is_empty();
    let before_commit = store.get_sandbox(&ready.payload.id).await.unwrap();
    gate.release();
    let result = task.await.unwrap().unwrap();
    assert!(!premature, "uncommitted consumption must not refill");
    assert!(before_commit.is_none());
    assert_eq!(created(result).id, ready.payload.id);
    let handed = consumed.take();
    assert_eq!(handed.len(), 1, "{handed:?}");
    assert!(!handed[0].operation_id.is_empty());
    assert_eq!(handed[0].reservation_id, ready.payload.id.as_str());
    assert_eq!(handed[0].sandbox_id, ready.payload.id.as_str());
    assert_eq!(handed[0].lane, WarmPoolLane::Agent);
    assert_eq!(handed[0].commit, PreparedCommit::Confirmed);
    assert!(matches!(
        admit_at(&store, request, NOW).await.unwrap(),
        SandboxAdmissionResult::Existing(_)
    ));
    assert!(consumed.take().is_empty());
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let reservations = records(&store).await;
    assert_eq!(
        reservations
            .iter()
            .filter(|r| r.payload.state == WarmSandboxState::Preparing)
            .count(),
        1
    );
    assert_eq!(
        reservations
            .iter()
            .filter(|r| r.payload.state == WarmSandboxState::Claimed)
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_refill_ignores_misses_replays_and_failed_admission() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let consumed = Handoffs::connect(&store);
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let plan = plan();
    let request = admission(&store, &plan, "owner", "no-target").await;
    assert!(matches!(
        admit_at(&store, request.clone(), NOW).await.unwrap(),
        SandboxAdmissionResult::Created(_)
    ));
    assert!(consumed.take().is_empty());
    assert!(matches!(
        admit_at(&store, request, NOW).await.unwrap(),
        SandboxAdmissionResult::Existing(_)
    ));
    assert!(consumed.take().is_empty());
    let mut denied = admission(&store, &plan, "owner", "denied").await;
    denied.live_limit = 0;
    assert!(admit_at(&store, denied, NOW).await.is_err());
    assert!(consumed.take().is_empty());
    let rendered = metrics.render();
    let counters = rendered
        .lines()
        .filter(|line| line.starts_with("cma_native_prepared_admissions_total{"))
        .collect::<Vec<_>>();
    assert_eq!(counters.len(), 2, "{rendered}");
    for outcome in ["miss_target_disabled", "replay"] {
        assert!(
            counters
                .iter()
                .any(|line| line.contains(&format!("outcome=\"{outcome}\""))
                    && line.contains("class=\"plain\"")
                    && line.contains("origin=\"lifecycle\"")
                    && line.ends_with(" 1")),
            "{rendered}"
        );
    }
    assert!(rendered.contains("cma_native_prepared_admission_seconds_count"));
    assert!(!rendered.contains("sbx_"));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_hit_metrics_and_refill_cover_plain_and_machine() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    for machine in [false, true] {
        let (client, name, store) = database().await;
        open_ready_fixture::install_admission_routing(&store);
        let desired = if machine {
            super::super::machine_tests::machine_plan()
        } else {
            plan()
        };
        let store = store
            .with_machine_runtime_version(machine.then(|| desired.warm.runtime_version.clone()));
        store
            .reconcile_native_prepared_class(Some(&desired), 1, NOW, machine)
            .await
            .unwrap();
        let reservation = if machine {
            super::super::machine_tests::ready_machine(&store).await
        } else {
            publish_ready(&store).await
        };
        let consumed = Handoffs::connect(&store);
        let request = admission(&store, &desired, "owner", "metric-hit").await;
        let result = created(admit_at(&store, request, NOW).await.unwrap());
        assert_eq!(result.id, reservation.payload.id);
        let handed = consumed.take();
        assert_eq!(handed.len(), 1, "{handed:?}");
        assert_eq!(handed[0].sandbox_id, reservation.payload.id.as_str());
        let lane = if machine {
            WarmPoolLane::Machine
        } else {
            WarmPoolLane::Agent
        };
        assert_eq!(handed[0].lane, lane);
        client.database(&name).drop().await.unwrap();
    }
    let rendered = metrics.render();
    let counters = rendered
        .lines()
        .filter(|line| line.starts_with("cma_native_prepared_admissions_total{"))
        .collect::<Vec<_>>();
    assert_eq!(counters.len(), 2, "{rendered}");
    for class in ["plain", "machine"] {
        assert!(
            counters
                .iter()
                .any(|line| line.contains(&format!("class=\"{class}\""))
                    && line.contains("outcome=\"hit\"")
                    && line.contains("origin=\"lifecycle\"")
                    && line.ends_with(" 1")),
            "{rendered}"
        );
    }
}
