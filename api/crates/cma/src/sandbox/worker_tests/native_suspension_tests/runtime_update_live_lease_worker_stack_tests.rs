//! Production tests on 2 MiB Tokio workers for the live-lease
//! selectors. Each fixture is seeded with those selectors' own fixture on a
//! large-stack setup thread. The measured workers then run the scheduler's
//! sweep body, `SandboxWorker::run_due_in`, as the spawned production sweep
//! task does, for a worker composed with the shipped `RetainedSandboxEffects`.
//! The sweep claims the admitted operation and runs the numbered dispatcher,
//! timeout guard, Phase B effect and Phase C publication inline. Custody is
//! renewed by the Manager during the held Image participant read and by the
//! single-replica loop in the other sweeps. Receiver custody uses the update
//! fixture's receiver. Production tracing events mark the measured branch.
use super::*;
use crate::agent_manager::takeover::{CustodyRequest, MongoOperationGrant, ReceiverGrantStore};
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use layer3_adapter::{owner_protocol::SANDBOX_RECEIVER_LEASE_MS, SandboxAdapter as _};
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
        .name("worker-stack-fixture-thread".into())
        .stack_size(SETUP_STACK)
        .spawn(move || handle.block_on(build()))
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

struct SweepFixtureReceiver {
    grants: MongoOperationGrant,
    adapter: Arc<UpdateRuntime>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for SweepFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if claim.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return UpdateFixtureReceiver(self.grants.store.as_ref().clone())
                .confirm_operation(scope, claim)
                .await;
        }
        // Acquire the running original from its admitted binding, and the
        // replacement from its recorded dispatch. Both must be live at the adapter.
        let started = Instant::now();
        let Some(grant) = self
            .grants
            .committed_grant(scope, CustodyRequest::Operation(claim))
            .await?
        else {
            return Ok(None);
        };
        let observed = self
            .adapter
            .runtime_status(&grant.target.handle)
            .await
            .and_then(|status| status.ready_process_identity().map_err(Into::into))
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let valid_until = grant
            .until
            .min(started + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS));
        if observed != grant.target.runtime || Instant::now() >= valid_until {
            return Ok(None);
        }
        Ok(Some(SandboxOperationAuthority::Receiver(
            ConfirmedSandboxReceiver {
                handle: grant.target.handle,
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: SandboxTransportOwner {
                        protocol: OWNER_PROTOCOL_VERSION,
                        runtime: observed,
                        instance_id: grant.target.member,
                        epoch: grant.target.epoch,
                    },
                },
                valid_until,
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        )))
    }
}

/// Compose the production sweep with fixture routing and client-matched effects.
/// Claims and renewal use the original fixture store.
fn sweep_worker(
    fixture: &Fixture,
    worker: Arc<SandboxWorker>,
    credentials: Arc<MemoryCredentials>,
    claim: &OperationContext,
    named_effects: Option<(Arc<MongoSandboxStore>, Arc<MongoSandboxCredentialStore>)>,
) -> (Arc<SandboxWorker>, DispatchRouting) {
    let routing = fixture_placement(claim);
    let (effect_store, custody) =
        named_effects.unwrap_or_else(|| (fixture.store.clone(), fixture.custody.clone()));
    worker
        .install_scoped_operations(
            fixture.store.clone(),
            SweepFixtureReceiver {
                grants: MongoOperationGrant {
                    store: fixture.store.clone(),
                    routing: routing.clone(),
                },
                adapter: fixture.adapter.clone(),
            },
            RetainedSandboxEffects {
                worker: Arc::downgrade(&worker),
                store: effect_store.clone(),
                managed_credentials: None,
                credential_store: custody.clone(),
                image_update: NativeImageUpdate::new(
                    effect_store,
                    fixture.adapter.clone(),
                    Arc::new(NoopFundingAdapter),
                    credentials,
                    custody,
                    "test".into(),
                ),
            },
        )
        .unwrap();
    (worker, routing)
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
    // Suspend the original, launch one target, and execute one reopen batch.
    let (suspends, launches, _, executions) = fixture.adapter.mutations();
    assert_eq!(suspends, 1);
    assert_eq!((launches, executions), (1, 1));
    eprintln!(
        "worker-stack op8 published operation={} generation={} fence={}",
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
        "worker-stack op7 published operation={} revision={}",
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
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &update, None);
    let (swept, entry) = sweep(&workers, "op8-slow-boot", worker, routing);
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
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &update, None);
    let (swept, entry) = sweep(&workers, "op8-managed-desktop", worker, routing);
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
    let (update, worker, credentials, renewal, manager) = on_setup(&setup, move || async move {
        let (worker, credentials) =
            restore_held_worker(prepared.store.clone(), prepared.adapter.clone()).await;
        let manager = prepared.install_manager_renewal(&worker).await;
        let update = prepared.admit_for(&prepared.update, RACE_ADMITTED_MS).await;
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
        (update, worker, credentials, renewal, manager)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &update, None);
    let (swept, entry) = sweep(&workers, "op8-participants", worker, routing);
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
        manager.drain().await.unwrap();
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
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &revive, None);
    let (swept, entry) = sweep(&workers, "op7-restore-check", worker, routing);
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
        let (clock_held, client) = prepared.store_named(CLOCK_APP).await;
        let custody =
            MongoSandboxStore::retained_revive_fixture_custody(&client, &prepared.db).await;
        let clock_held = (Arc::new(clock_held), Arc::new(custody));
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
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &revive, Some(clock_held));
    let (swept, entry) = sweep(&workers, "op7-held-clock", worker, routing);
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
    let (worker, routing) = sweep_worker(&fixture, worker, credentials, &revive, None);
    let (swept, entry) = sweep(&workers, "op7-expired", worker, routing);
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
        eprintln!("worker-stack op7 refused operation={}", revive.lease.op_id);
        drop_database(&checked).await;
    });
    workers.verify(sites);
}
