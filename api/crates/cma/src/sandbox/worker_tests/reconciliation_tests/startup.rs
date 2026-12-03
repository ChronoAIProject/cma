use super::*;
mod fixture {
    include!("startup_fixture.rs");

    use crate::store::MongoSandboxStore;
    use mongodb::{Client, Database};

    pub(super) async fn fenced(
        count: usize,
        headroom: Option<usize>,
        fail: Option<usize>,
    ) -> (Fixture, Database) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let client = Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!("cma_b6_batch_{}", uuid::Uuid::new_v4().simple()));
        let store = Arc::new(
            MongoSandboxStore::open(&client, database.name())
                .await
                .unwrap(),
        );
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let mut base = harness.create().await;
        let now = SystemTime::now();
        let at = rfc3339_at(now);
        base.status = SandboxStatus::Active;
        base.work.settle(at.clone());
        base.hydrate_operation_lease(None);
        base.lifecycle.runtime_generation_high_water = 1;
        assert!(base.lifecycle.home.is_none());
        let mut authority = BTreeMap::new();
        for index in 0..count {
            let mut sandbox = base.clone();
            sandbox.id = SandboxId(format!("sbx_startup_{index:03}"));
            sandbox.name = format!("startup-{index}");
            sandbox.revision = 1;
            let handle = harness
                .adapter
                .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                    1,
                    sandbox_spec(&sandbox, "test").unwrap(),
                ))
                .await
                .unwrap();
            sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
                runtime_id: handle.0,
                runtime_version: CodexSandboxSpec::default().deployment.image.uri,
                provision_generation: Some(1),
                boot_id: None,
                bound_at: at.clone(),
            });
            store.create_sandbox(sandbox.clone()).await.unwrap();
            authority.insert(sandbox.id.clone(), sandbox);
        }
        let mut orphan = sandbox_spec(&base, "test").unwrap();
        orphan.sandbox_id = "sbx_startup_orphan".into();
        harness.adapter.provision(&orphan).await.unwrap();
        let inventory = harness.adapter.runtime_inventory().await.unwrap();
        let control = Control::new(count, fail, None, Duration::ZERO);
        let adapter = CodexAdapter::with_backend(
            Backend {
                inner: harness.backend.clone(),
                control: control.clone(),
                headroom,
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(Arc::new(Homes(control.clone())));
        let reconciler = SandboxReconciler::new(
            store,
            Arc::new(adapter),
            Arc::new(harness.policy),
            "test".into(),
        );
        (
            Fixture {
                reconciler,
                control,
                authority,
                inventory,
                now,
            },
            database,
        )
    }
}

use fixture::fixture;

async fn wait_for_count<T>(
    startup: &mut std::pin::Pin<&mut impl std::future::Future<Output = T>>,
    counter: &AtomicUsize,
    expected: usize,
) {
    let stop_at = std::time::Instant::now() + Duration::from_secs(10);
    tokio::select! {
        biased;
        () = async {
            while counter.load(Ordering::SeqCst) < expected {
                assert!(std::time::Instant::now() < stop_at, "startup did not reach {expected}");
                tokio::task::yield_now().await;
            }
        } => {}
        _ = startup => panic!("startup ended before reaching {expected}"),
    }
    assert_eq!(counter.load(Ordering::SeqCst), expected);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_thirty_four_bindings_finish_before_orphan_and_home_cleanup() {
    for (exclusive, peak, seconds) in [(false, 1, 102), (true, 8, 15)] {
        let (fixture, database) = fixture::fenced(34, Some(34), None).await;
        let startup = async {
            if exclusive {
                fixture
                    .reconciler
                    .initialize_before_workers(fixture.now)
                    .await
            } else {
                fixture.reconciler.initialize(fixture.now).await
            }
        };
        tokio::pin!(startup);
        drive_batch(
            &mut startup,
            &fixture.control,
            34,
            peak,
            Duration::from_secs(3),
            Duration::from_secs(seconds),
        )
        .await;
        assert_eq!(fixture.control.started.load(Ordering::SeqCst), 34);
        assert_eq!(fixture.control.settled.load(Ordering::SeqCst), 34);
        assert_eq!(fixture.control.peak.load(Ordering::SeqCst), peak);
        assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
        database.drop().await.unwrap();
    }
}

/// A non-transient runtime refusal still stops startup; see `transient` for the
/// unreachable-runtime case that defers one binding instead.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_error_waits_for_started_adoptions_and_never_enters_cleanup() {
    let (fixture, database) = fixture::fenced(12, Some(12), Some(2)).await;
    let startup = fixture.reconciler.initialize_before_workers(fixture.now);
    tokio::pin!(startup);
    wait_for_count(&mut startup, &fixture.control.started, 8).await;
    fixture.control.gates[2].add_permits(1);
    wait_for_count(&mut startup, &fixture.control.settled, 1).await;
    assert_eq!(fixture.control.started.load(Ordering::SeqCst), 8);
    assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 0);
    for (index, gate) in fixture.control.gates.iter().take(8).enumerate() {
        if index != 2 {
            gate.add_permits(1);
        }
    }
    assert!(startup.await.is_err());
    assert_eq!(fixture.control.started.load(Ordering::SeqCst), 8);
    assert_eq!(fixture.control.settled.load(Ordering::SeqCst), 8);
    assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 0);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_full_batch_capacity_and_exclusive_context_select_the_real_path() {
    for (headroom, exclusive, expected_peak, reason) in [
        (Some(9), true, 8, "none"),
        (Some(8), true, 1, "capacity_limited"),
        (None, true, 1, "capacity_unknown"),
        (Some(100), false, 1, "nonexclusive_context"),
    ] {
        let (fixture, database) = fixture::fenced(9, headroom, None).await;
        assert_eq!(
            fixture.reconciler.startup_binding_schedule(
                &fixture.authority,
                &fixture.inventory,
                exclusive
            ),
            (expected_peak, reason)
        );
        let startup = async {
            if exclusive {
                fixture
                    .reconciler
                    .initialize_before_workers(fixture.now)
                    .await
            } else {
                fixture.reconciler.initialize(fixture.now).await
            }
        };
        tokio::pin!(startup);
        for offset in (0..9).step_by(expected_peak) {
            let end = (offset + expected_peak).min(9);
            wait_for_count(&mut startup, &fixture.control.started, end).await;
            for gate in &fixture.control.gates[offset..end] {
                gate.add_permits(1);
            }
        }
        startup.await.unwrap();
        assert_eq!(fixture.control.peak.load(Ordering::SeqCst), expected_peak);
        assert_eq!(fixture.control.settled.load(Ordering::SeqCst), 9);
        assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 1);
        database.drop().await.unwrap();
    }
}

async fn drive_batch(
    startup: &mut std::pin::Pin<
        &mut impl std::future::Future<Output = Result<(), SandboxStoreError>>,
    >,
    control: &fixture::Control,
    count: usize,
    peak: usize,
    cost: Duration,
    expected: Duration,
) {
    // Keep Mongo I/O from auto-advancing the paused scheduler clock. Each
    // provider wave takes exactly its synthetic cost, independent of DB latency.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let clock_guard = tokio::task::spawn_blocking(move || held.recv());
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    for offset in (0..count).step_by(peak) {
        let end = (offset + peak).min(count);
        wait_for_count(startup, &control.started, end).await;
        assert_eq!(control.settled.load(Ordering::SeqCst), offset);
        assert_eq!(control.cleanup.load(Ordering::SeqCst), 0);
        assert_eq!(control.homes.load(Ordering::SeqCst), 0);
        tokio::time::advance(cost).await;
        for gate in &control.gates[offset..end] {
            gate.add_permits(1);
        }
    }
    startup.await.unwrap();
    assert_eq!(started.elapsed(), expected);
    tokio::time::resume();
    release.send(()).unwrap();
    clock_guard.await.unwrap().unwrap();
}

#[path = "startup_targets.rs"]
mod targets;
#[path = "startup_transient.rs"]
mod transient;
