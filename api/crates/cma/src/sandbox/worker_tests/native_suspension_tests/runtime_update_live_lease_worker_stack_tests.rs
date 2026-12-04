//! Part E production witnesses on 2 MiB Tokio workers for the live-lease
//! selectors. Each fixture is seeded with those selectors' own fixture on a
//! large-stack setup thread. The measured workers then run the scheduler's
//! sweep body, `SandboxWorker::run_due_in`, as the spawned production sweep
//! task does, for a worker composed with the shipped `RetainedSandboxEffects`.
//! The sweep claims the admitted operation and runs the numbered dispatcher,
//! timeout guard, Phase B effect and Phase C publication inline. Custody is
//! renewed by the dispatcher's single-replica renewal loop; receiver custody
//! uses the update fixture's receiver. Production tracing events inside the
//! branch are the debugger-free markers.
use super::*;
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use std::time::SystemTime;

const SETUP_STACK: usize = 64 * 1024 * 1024;
const DISPATCHED: &str = "Sandbox operation dispatch completed";
const TERMINAL: &str = "Sandbox operation dispatch";
const BOOTED: &str = "Image update target boot confirmed";
const SENT: &str = "sending retained reopen batch";
const PUBLISHED: &str = "Image update reopen publication confirmed";

/// Run `build`'s future on a large-stack thread against the setup runtime,
/// so fixture futures need not be `Send` and never touch a measured worker.
fn on_setup<T, F>(setup: &tokio::runtime::Runtime, build: impl FnOnce() -> F + Send + 'static) -> T
where
    T: Send + 'static,
    F: Future<Output = T>,
{
    let handle = setup.handle().clone();
    std::thread::Builder::new()
        .name("parte-fixture-thread".into())
        .stack_size(SETUP_STACK)
        .spawn(move || handle.block_on(build()))
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// A fresh fixture worker composed for the production sweep. Its Phase B
/// effects read through `effect_store`; claims and renewal use the fixture
/// store.
fn sweep_worker(
    fixture: &Fixture,
    effect_store: Arc<MongoSandboxStore>,
    worker: Arc<SandboxWorker>,
    credentials: Arc<MemoryCredentials>,
) -> Arc<SandboxWorker> {
    worker
        .install_scoped_operations(
            fixture.store.clone(),
            UpdateFixtureReceiver(fixture.store.as_ref().clone()),
            RetainedSandboxEffects {
                worker: Arc::downgrade(&worker),
                store: effect_store.clone(),
                managed_credentials: None,
                credential_store: fixture.custody.clone(),
                image_update: NativeImageUpdate::new(
                    effect_store,
                    fixture.adapter.clone(),
                    Arc::new(NoopFundingAdapter),
                    credentials,
                    fixture.custody.clone(),
                    "test".into(),
                ),
            },
        )
        .unwrap();
    worker
}

/// One scheduler sweep as a task of the measured workers.
fn sweep(
    workers: &Workers,
    what: &'static str,
    worker: Arc<SandboxWorker>,
    routing: DispatchRouting,
) -> (Result<usize, SandboxStoreError>, (String, Site)) {
    on_workers(
        workers,
        what,
        Box::pin(async move { worker.run_due_in(SystemTime::now(), &routing).await }),
    )
}

/// The Op 8 terminal effects the live-lease selectors assert, plus the
/// settled receipt of the original operation.
async fn published_update(fixture: &Fixture, update: &OperationContext) {
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.runtime.as_ref().unwrap().runtime_version, TARGET);
    let settled = fixture
        .store
        .read_settled_image_update(&active)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.operation_id, update.lease.op_id);
    assert_eq!(settled.target_image, TARGET);
    assert!(!settled.rollback);
    // One target launch and exactly one reopen batch execution.
    let (_, launches, _, executions) = fixture.adapter.mutations();
    assert_eq!((launches, executions), (1, 1));
    eprintln!(
        "parte-witness op8 published operation={} generation={} fence={}",
        settled.operation_id, settled.generation, settled.write_fence
    );
}

/// The Revive terminal effects the live-lease selectors assert.
async fn revived(fixture: &Fixture, revive: &OperationContext) {
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.runtime.as_ref().unwrap().runtime_version, TARGET);
    eprintln!(
        "parte-witness op7 published operation={} revision={}",
        revive.lease.op_id, active.revision
    );
}

/// The successful sweep's markers: the dispatch outcome and the shipped
/// Phase C terminal, both inside the measured task.
fn published_sites(capture: &Capture, what: &str) -> Vec<(String, Site)> {
    let mut sites = capture.sites(what, SENT, &[]);
    sites.extend(capture.sites(what, DISPATCHED, &[("outcome", "Some(Published)")]));
    sites.extend(capture.sites(what, TERMINAL, &[("event", "terminal_applied")]));
    sites
}

async fn drop_database(fixture: &Fixture) {
    fixture.client.database(&fixture.db).drop().await.unwrap();
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn image_update_reopens_after_a_slow_target_boot_on_two_mib_sweep_workers() {
    record_environment("op8-slow-boot");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, Fixture::new));
    let prepared = fixture.clone();
    let (update, worker, credentials) = on_setup(&setup, move || async move {
        let update = prepared.admit_for(&prepared.update, RACE_ADMITTED_MS).await;
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        // The boot outlasts the admitted expiry; the worker's renewal keeps
        // the same operation live.
        prepared
            .adapter
            .during_next_boot(prepared.outlast(&update, false));
        (update, worker, credentials)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, fixture.store.clone(), worker, credentials);
    let (swept, entry) = sweep(
        &workers,
        "op8-slow-boot",
        worker,
        fixture_placement(&update),
    );
    assert_eq!(swept.unwrap(), 1);
    let mut sites = vec![entry];
    sites.extend(capture.sites("op8-slow-boot", BOOTED, &[]));
    sites.extend(capture.sites("op8-slow-boot", PUBLISHED, &[]));
    sites.extend(published_sites(&capture, "op8-slow-boot"));
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        published_update(&checked, &update).await;
        drop_database(&checked).await;
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn managed_desktop_image_update_reopens_on_two_mib_sweep_workers() {
    record_environment("op8-managed-desktop");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, || Fixture::with_desktop(true)));
    let prepared = fixture.clone();
    let (update, worker, credentials) = on_setup(&setup, move || async move {
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        (prepared.update.clone(), worker, credentials)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, fixture.store.clone(), worker, credentials);
    let (swept, entry) = sweep(
        &workers,
        "op8-managed-desktop",
        worker,
        fixture_placement(&update),
    );
    assert_eq!(swept.unwrap(), 1);
    let mut sites = vec![entry];
    sites.extend(capture.sites("op8-managed-desktop", BOOTED, &[]));
    sites.extend(capture.sites("op8-managed-desktop", PUBLISHED, &[]));
    sites.extend(published_sites(&capture, "op8-managed-desktop"));
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        published_update(&checked, &update).await;
        drop_database(&checked).await;
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn image_update_reopens_while_participants_are_held_on_two_mib_sweep_workers() {
    record_environment("op8-participants");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, Fixture::new));
    let prepared = fixture.clone();
    let (update, worker, credentials, renewal) = on_setup(&setup, move || async move {
        let update = prepared.admit_for(&prepared.update, RACE_ADMITTED_MS).await;
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        // The paused Agents are read after the snapshot that carries
        // custody. The executing worker renews custody while that read is
        // held.
        let agents = format!("{}.agents", prepared.db);
        let (hold, renewal) = prepared.hold_while_renewing(
            &update,
            doc! {"failCommands": ["find"], "namespace": agents},
            Renewal::Worker,
        );
        prepared.adapter.during_next_boot(hold);
        (update, worker, credentials, renewal)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, fixture.store.clone(), worker, credentials);
    let (swept, entry) = sweep(
        &workers,
        "op8-participants",
        worker,
        fixture_placement(&update),
    );
    assert_eq!(swept.unwrap(), 1);
    let mut sites = vec![entry];
    sites.extend(capture.sites("op8-participants", PUBLISHED, &[]));
    sites.extend(published_sites(&capture, "op8-participants"));
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        let renewed = renewal
            .await
            .expect("custody was renewed while the participants read was held");
        assert!(renewed > update.lease.lease_until_ms);
        published_update(&checked, &update).await;
        drop_database(&checked).await;
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_reopens_after_a_held_restore_check_on_two_mib_sweep_workers() {
    record_environment("op7-restore-check");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, Fixture::new));
    let prepared = fixture.clone();
    let (revive, worker, credentials) = on_setup(&setup, move || async move {
        // Op 8 and Pause are fixture setup on the setup thread.
        let revive = prepared.paused_revive().await;
        let revive = prepared.admit_for(&revive, RACE_ADMITTED_MS).await;
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        credentials.during_next_restore(prepared.outlast(&revive, false));
        (revive, worker, credentials)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, fixture.store.clone(), worker, credentials);
    let (swept, entry) = sweep(
        &workers,
        "op7-restore-check",
        worker,
        fixture_placement(&revive),
    );
    assert_eq!(swept.unwrap(), 1);
    let mut sites = vec![entry];
    sites.extend(published_sites(&capture, "op7-restore-check"));
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        revived(&checked, &revive).await;
        drop_database(&checked).await;
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_reopens_while_the_clock_sample_is_held_on_two_mib_sweep_workers() {
    record_environment("op7-held-clock");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, Fixture::new));
    let prepared = fixture.clone();
    let (revive, worker, credentials, clock_held, renewal) = on_setup(&setup, move || async move {
        let revive = prepared.paused_revive().await;
        let revive = prepared.admit_for(&revive, RACE_ADMITTED_MS).await;
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        // Only the effect store's client names itself, so only the Revive
        // clock sample is held; claims and renewal use the fixture client.
        let clock_held = Arc::new(prepared.store_named(CLOCK_APP).await);
        let (hold, renewal) = prepared.hold_while_renewing(
            &revive,
            doc! {"failCommands": ["hello"], "appName": CLOCK_APP},
            Renewal::Worker,
        );
        prepared.adapter.during_next_boot(hold);
        (revive, worker, credentials, clock_held, renewal)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, clock_held, worker, credentials);
    let (swept, entry) = sweep(
        &workers,
        "op7-held-clock",
        worker,
        fixture_placement(&revive),
    );
    assert_eq!(swept.unwrap(), 1);
    let mut sites = vec![entry];
    sites.extend(published_sites(&capture, "op7-held-clock"));
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        let renewed = renewal
            .await
            .expect("custody was renewed while the clock sample was held");
        assert!(renewed > revive.lease.lease_until_ms);
        revived(&checked, &revive).await;
        drop_database(&checked).await;
    });
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_refuses_custody_expired_during_the_boot_on_two_mib_sweep_workers() {
    record_environment("op7-expired");
    let setup = setup_runtime();
    let fixture = Arc::new(on_setup(&setup, Fixture::new));
    let prepared = fixture.clone();
    let (revive, worker, credentials, before) = on_setup(&setup, move || async move {
        let revive = prepared.paused_revive().await;
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        // Admit last, so the brief custody starts just before the sweep.
        let revive = prepared.admit_briefly(&revive).await;
        let before = prepared.adapter.mutations();
        prepared
            .adapter
            .during_next_boot(prepared.outlast(&revive, false));
        (revive, worker, credentials, before)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let worker = sweep_worker(&fixture, fixture.store.clone(), worker, credentials);
    let (swept, entry) = sweep(&workers, "op7-expired", worker, fixture_placement(&revive));
    // Lost custody is not a completed operation.
    assert_eq!(swept.unwrap(), 0);
    let mut sites = vec![entry];
    sites.extend(capture.sites(
        "op7-expired",
        DISPATCHED,
        &[("outcome", "Some(Superseded)")],
    ));
    assert!(capture.matching(SENT, &[]).is_empty(), "no reopen was sent");
    let checked = fixture.clone();
    on_setup(&setup, move || async move {
        let row = checked.row().await;
        assert_eq!(row.get_str("status").unwrap(), "reviving");
        assert!(!row.contains_key("op_revive_dispatch"));
        assert_eq!(
            checked.adapter.mutations().2,
            before.2,
            "no reopen was dispatched"
        );
        eprintln!("parte-witness op7 refused operation={}", revive.lease.op_id);
        drop_database(&checked).await;
    });
    workers.verify(sites);
}
