//! Op 8 and Op 7 authorize the reopen batch with renewed custody. Each slow
//! effect below outlasts the expiry admitted with its context. Renewal in the
//! record keeps the same operation live, and a lease without that renewal
//! must fail closed as lost custody, before any reopen is dispatched.
//! Renewal can also land between the custody read and the clock sample, or
//! after the snapshot the participants are collected from. A server-held
//! read places it there on purpose, and live custody must still reopen.

use super::provider::{BootHook, UpdateRuntime};
use super::*;
use crate::agent_manager::AgentManager;
use crate::sandbox::worker::SandboxWorkerDependencies;
use crate::sandbox::worker_tests::{MemoryCredentials, WorkspaceRecorder};
use crate::sandbox::LiveAgentRegistry;
use crate::store::agent_ownership::MongoAgentOwnership;
use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use tokio::sync::oneshot;

#[path = "runtime_update_live_lease_worker_stack_tests.rs"]
mod worker_stack;

/// Custody remaining at admission. Each slow effect outlasts it.
const ADMITTED_MS: i64 = 1_500;
/// Custody admitted for a renewal race. It covers every step before the
/// held command, which the server holds well past it.
const RACE_ADMITTED_MS: i64 = 3_000;
const RACE_HOLD_MS: i64 = RACE_ADMITTED_MS + 2_000;
/// The application name of the only client whose clock sample is held.
const CLOCK_APP: &str = "cma-revive-clock-witness";

/// Who extends custody while a command is held.
#[derive(Clone, Copy)]
enum Renewal {
    /// The executing worker's own background renewer, observed in the record.
    Worker,
    /// This fixture, with the renewer's single-field write, where the effect
    /// runs without a worker that renews it.
    Fixture,
}

struct Fixture {
    client: mongodb::Client,
    db: String,
    store: Arc<MongoSandboxStore>,
    rows: Collection<Document>,
    adapter: Arc<UpdateRuntime>,
    worker: Arc<SandboxWorker>,
    effects: UpdateEffects,
    custody: Arc<MongoSandboxCredentialStore>,
    sandbox: Sandbox,
    update: OperationContext,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_desktop(false).await
    }

    async fn with_desktop(managed_desktop: bool) -> Self {
        let (client, db, store) = database().await;
        let store = Arc::new(store);
        let (sandbox, update) = store
            .seed_worker_image_update_fixture(TARGET, managed_desktop, "fixture-member")
            .await;
        let (rotating, _) = store
            .read_image_update_target(&update)
            .await
            .unwrap()
            .unwrap();
        let agent = store
            .seed_parked_image_update_agent(&rotating, &update)
            .await;
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
        store.seed_image_update_custody(&sandbox, &custody).await;
        let adapter = Arc::new(UpdateRuntime::new(&sandbox, &agent, false));
        adapter.accept_next_batch_reply();
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
            .await
            .credentials;
        let effects = UpdateEffects(NativeImageUpdate::new(
            store.clone(),
            adapter.clone(),
            Arc::new(NoopFundingAdapter),
            credentials,
            custody.clone(),
            "test".into(),
        ));
        let rows = client.database(&db).collection("sandboxes");
        Self {
            client,
            db,
            store,
            rows,
            adapter,
            worker,
            effects,
            custody,
            sandbox,
            update,
        }
    }

    /// Use the Manager's Mongo-backed renewal task for the worker under test.
    /// Keep the Manager alive through publication and drain it before teardown.
    async fn install_manager_renewal(&self, worker: &SandboxWorker) -> Arc<AgentManager> {
        let store = MongoAgentOwnership::open(&self.client, &self.db)
            .await
            .unwrap();
        let ownership = OwnershipCoordinator::register(
            Arc::new(store),
            Member {
                instance_id: self.update.lease.owner_member.clone(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let manager = AgentManager::for_test(
            ownership.clone(),
            self.store.clone(),
            Arc::new(LiveAgentRegistry::default()),
        );
        manager
            .register_lifecycle(crate::agent_lifecycle::LifecycleDrain::fixture(1))
            .unwrap();
        manager.activate().await.unwrap();
        worker.install_lifecycle_renewal(ownership).unwrap();
        manager
    }

    /// Shorten the admitted custody in the record and in the caller's
    /// context alike, so that the next slow effect outlasts it.
    async fn admit_briefly(&self, ctx: &OperationContext) -> OperationContext {
        self.admit_for(ctx, ADMITTED_MS).await
    }

    async fn admit_for(&self, ctx: &OperationContext, ms: i64) -> OperationContext {
        let mut brief = ctx.clone();
        brief.lease.lease_until_ms = server_ms(&self.store).await + ms;
        set_lease_until(&self.rows, &self.sandbox.id, brief.lease.lease_until_ms).await;
        brief
    }

    /// Have the server hold the next command that `data` selects, past the
    /// admitted expiry. The receiver yields the expiry that renewal set while
    /// the command was held.
    fn hold_while_renewing(
        &self,
        ctx: &OperationContext,
        mut data: Document,
        renewal: Renewal,
    ) -> (BootHook, oneshot::Receiver<i64>) {
        let (client, store, rows) = (self.client.clone(), self.store.clone(), self.rows.clone());
        let (id, admitted) = (self.sandbox.id.clone(), ctx.lease.lease_until_ms);
        let (renewed, observed) = oneshot::channel();
        let hook = Box::pin(async move {
            let admin = client.database("admin");
            data.insert("blockConnection", true);
            data.insert("blockTimeMS", RACE_HOLD_MS);
            let armed = admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand",
                    "mode": {"times": 1},
                    "data": data,
                })
                .await
                .unwrap();
            let entered = match armed.get("count") {
                Some(Bson::Int32(count)) => i64::from(*count),
                Some(Bson::Int64(count)) => *count,
                other => panic!("failCommand count is missing: {other:?}"),
            };
            tokio::spawn(async move {
                admin
                    .run_command(doc! {
                        "waitForFailPoint": "failCommand",
                        "timesEntered": entered + 1,
                        "maxTimeMS": 30_000_i64,
                    })
                    .await
                    .unwrap();
                // The hold began when the failpoint was entered.
                let held_until = server_ms(&store).await + RACE_HOLD_MS;
                let until = match renewal {
                    Renewal::Worker => loop {
                        let until = lease_until(&rows, &id).await;
                        if until > admitted {
                            break until;
                        }
                        assert!(
                            server_ms(&store).await < held_until,
                            "the worker did not renew custody while the command was held",
                        );
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    },
                    Renewal::Fixture => {
                        while server_ms(&store).await <= admitted + 200 {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        let until = server_ms(&store).await + 60_000;
                        set_lease_until(&rows, &id, until).await;
                        until
                    }
                };
                let _ = renewed.send(until);
            });
        }) as BootHook;
        (hook, observed)
    }

    async fn store_named(&self, app: &str) -> (MongoSandboxStore, mongodb::Client) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
        let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
        options.app_name = Some(app.into());
        let client = mongodb::Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &self.db).await.unwrap();
        (store, client)
    }

    /// Wait until the admitted expiry has passed on the store clock. Then
    /// renew the same custody as the background renewer does, if asked.
    fn outlast(&self, ctx: &OperationContext, renew: bool) -> BootHook {
        let (store, rows) = (self.store.clone(), self.rows.clone());
        let (id, admitted) = (self.sandbox.id.clone(), ctx.lease.lease_until_ms);
        Box::pin(async move {
            while server_ms(&store).await <= admitted + 200 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if renew {
                let renewed = server_ms(&store).await + 60_000;
                set_lease_until(&rows, &id, renewed).await;
            }
        })
    }

    async fn row(&self) -> Document {
        self.rows
            .find_one(doc! {"_id": self.sandbox.id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    /// Publish Op 8 and Pause, then admit Revive on the updated image. The
    /// setup is built in this synchronous frame and pinned on the heap, so
    /// a scenario keeps only a pointer while it runs.
    fn paused_revive(&self) -> LocalBoxFuture<'_, OperationContext> {
        Box::pin(self.publish_update_then_pause())
    }

    async fn publish_update_then_pause(&self) -> OperationContext {
        assert_eq!(
            Box::pin(execute_fixture_update(
                &self.worker,
                &self.store,
                &self.update,
                &self.effects,
            ))
            .await
            .unwrap(),
            Outcome::Published,
        );
        let active = self
            .store
            .get_sandbox(&self.sandbox.id)
            .await
            .unwrap()
            .unwrap();
        let pause = self
            .store
            .admit_updated_sandbox_pause_fixture(&active)
            .await;
        let reply = placed_pause(&self.worker, &self.store, &pause)
            .await
            .unwrap_or_else(|_| panic!("the updated runtime must accept retained Pause"));
        assert_eq!(
            self.worker
                .publish_admitted_pause(&self.store, &pause, reply, &layer2_core::now_rfc3339())
                .await
                .unwrap(),
            Confirmed::Applied(()),
        );
        let paused = self
            .store
            .get_sandbox(&self.sandbox.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        self.adapter.accept_next_batch_reply();
        self.store
            .admit_updated_sandbox_revive_fixture(
                &paused,
                &pause.lease.owner_member,
                pause.owner_epoch,
            )
            .await
    }

    async fn drop(self) {
        self.client.database(&self.db).drop().await.unwrap();
    }
}

async fn server_ms(store: &MongoSandboxStore) -> i64 {
    store
        .sandbox_phases("rotating")
        .server_time_ms()
        .await
        .unwrap()
}

async fn lease_until(rows: &Collection<Document>, id: &SandboxId) -> i64 {
    let row = rows
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    row.get_document("op_lease")
        .and_then(|lease| lease.get_i64("lease_until_ms"))
        .unwrap()
}

/// The same single-field write as the custody renewer.
async fn set_lease_until(rows: &Collection<Document>, id: &SandboxId, until: i64) {
    let written = rows
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"op_lease.lease_until_ms": until}},
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
}

/// A worker whose restore authority check can be held, as a slow
/// credential provenance read would hold it.
async fn restore_held_worker(
    store: Arc<MongoSandboxStore>,
    adapter: Arc<UpdateRuntime>,
) -> (Arc<SandboxWorker>, Arc<MemoryCredentials>) {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let credentials = harness.credentials.clone();
    let worker = SandboxWorker::new(
        SandboxWorkerDependencies {
            store,
            adapter,
            credentials: harness.credentials,
            workspaces: Arc::new(WorkspaceRecorder {
                actions: harness.actions.clone(),
            }),
            registry: Arc::new(LiveAgentRegistry::default()),
        },
        SandboxWorkerConfig::new(
            "fixture-member",
            "test",
            crate::sandbox::worker_tests::runtime_image(),
            harness.policy,
        ),
    );
    (worker, credentials)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_reopens_with_custody_renewed_during_a_slow_target_boot() {
    Box::pin(slow_target_boot_scenario()).await;
}

async fn slow_target_boot_scenario() {
    let fixture = Fixture::new().await;
    let update = fixture.admit_briefly(&fixture.update).await;
    fixture
        .adapter
        .during_next_boot(fixture.outlast(&update, true));
    assert_eq!(
        Box::pin(execute_fixture_update(
            &fixture.worker,
            &fixture.store,
            &update,
            &fixture.effects,
        ))
        .await
        .unwrap(),
        Outcome::Published,
    );
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.runtime.unwrap().runtime_version, TARGET);
    // One target launch and exactly one reopen batch execution.
    let (_, launches, _, executions) = fixture.adapter.mutations();
    assert_eq!((launches, executions), (1, 1));
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_reopen_fails_closed_when_custody_expires_during_the_boot() {
    let fixture = Fixture::new().await;
    let update = fixture.admit_briefly(&fixture.update).await;
    fixture
        .adapter
        .during_next_boot(fixture.outlast(&update, false));
    assert_eq!(
        Box::pin(execute_fixture_update(
            &fixture.worker,
            &fixture.store,
            &update,
            &fixture.effects,
        ))
        .await
        .unwrap(),
        Outcome::Superseded,
    );
    let row = fixture.row().await;
    assert_eq!(row.get_str("status").unwrap(), "rotating");
    assert!(!row.contains_key("op_image_update_target_dispatch"));
    assert!(!row.contains_key("op_terminal_result"));
    let (_, _, attempts, executions) = fixture.adapter.mutations();
    assert_eq!((attempts, executions), (0, 0), "no reopen was dispatched");
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_reopens_with_custody_renewed_during_the_restore_check() {
    Box::pin(custody_renewed_during_restore_check_scenario()).await;
}

async fn custody_renewed_during_restore_check_scenario() {
    let fixture = Fixture::new().await;
    let revive = fixture.paused_revive().await;
    let revive = fixture.admit_briefly(&revive).await;
    let (worker, credentials) =
        restore_held_worker(fixture.store.clone(), fixture.adapter.clone()).await;
    credentials.during_next_restore(fixture.outlast(&revive, true));
    let receipt = placed_revive(
        &worker,
        &fixture.store,
        &fixture.store,
        &revive,
        &fixture.custody,
    )
    .await
    .unwrap_or_else(|error| panic!("renewed custody must reopen: {error:?}"));
    let now = server_ms(&fixture.store).await;
    assert_eq!(
        publish_revive(
            receipt,
            &fixture.store,
            &revive,
            now,
            &layer2_core::now_rfc3339()
        )
        .await
        .unwrap(),
        Confirmed::Applied(()),
    );
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.runtime.unwrap().runtime_version, TARGET);
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_reopen_fails_closed_when_custody_expires_during_the_boot() {
    Box::pin(custody_expires_during_boot_scenario()).await;
}

async fn custody_expires_during_boot_scenario() {
    let fixture = Fixture::new().await;
    let revive = fixture.paused_revive().await;
    let revive = fixture.admit_briefly(&revive).await;
    let before = fixture.adapter.mutations();
    fixture
        .adapter
        .during_next_boot(fixture.outlast(&revive, false));
    let result = placed_revive(
        &fixture.worker,
        &fixture.store,
        &fixture.store,
        &revive,
        &fixture.custody,
    )
    .await;
    match result {
        Err(PhaseBError::CustodyLost) => {}
        Err(other) => panic!("expired custody must be lost, not {other:?}"),
        Ok(_) => panic!("expired custody must not reopen"),
    }
    let row = fixture.row().await;
    assert_eq!(row.get_str("status").unwrap(), "reviving");
    assert!(!row.contains_key("op_revive_dispatch"));
    assert_eq!(
        fixture.adapter.mutations().2,
        before.2,
        "no reopen was dispatched"
    );
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_reopens_with_custody_renewed_while_participants_are_collected() {
    Box::pin(participants_collected_scenario()).await;
}

async fn participants_collected_scenario() {
    let fixture = Fixture::new().await;
    let manager = fixture.install_manager_renewal(&fixture.worker).await;
    let update = fixture.admit_for(&fixture.update, RACE_ADMITTED_MS).await;
    // The paused Agents are read after the snapshot that carries custody.
    // The executing worker renews custody while that read is held.
    let agents = format!("{}.agents", fixture.db);
    let (hold, renewal) = fixture.hold_while_renewing(
        &update,
        doc! {"failCommands": ["find"], "namespace": agents},
        Renewal::Worker,
    );
    fixture.adapter.during_next_boot(hold);
    assert_eq!(
        Box::pin(execute_fixture_update(
            &fixture.worker,
            &fixture.store,
            &update,
            &fixture.effects,
        ))
        .await
        .unwrap(),
        Outcome::Published,
    );
    let renewed = renewal
        .await
        .expect("custody was renewed while the participants read was held");
    assert!(renewed > update.lease.lease_until_ms);
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.runtime.unwrap().runtime_version, TARGET);
    let (_, launches, _, executions) = fixture.adapter.mutations();
    assert_eq!((launches, executions), (1, 1));
    manager.drain().await.unwrap();
    fixture.drop().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_reopens_with_custody_renewed_while_the_clock_sample_is_held() {
    Box::pin(custody_renewed_during_held_clock_sample_scenario()).await;
}

async fn custody_renewed_during_held_clock_sample_scenario() {
    let fixture = Fixture::new().await;
    let revive = fixture.paused_revive().await;
    let revive = fixture.admit_for(&revive, RACE_ADMITTED_MS).await;
    // Only the Revive store's client names itself, so only its clock
    // sample is held; the renewal reads the clock on the fixture client.
    let (clock_held, _) = fixture.store_named(CLOCK_APP).await;
    let (hold, renewal) = fixture.hold_while_renewing(
        &revive,
        doc! {"failCommands": ["hello"], "appName": CLOCK_APP},
        Renewal::Fixture,
    );
    fixture.adapter.during_next_boot(hold);
    let receipt = placed_revive(
        &fixture.worker,
        &fixture.store,
        &clock_held,
        &revive,
        &fixture.custody,
    )
    .await
    .unwrap_or_else(|error| panic!("renewed custody must reopen: {error:?}"));
    let renewed = renewal
        .await
        .expect("custody was renewed while the clock sample was held");
    assert!(renewed > revive.lease.lease_until_ms);
    let now = server_ms(&fixture.store).await;
    assert_eq!(
        publish_revive(
            receipt,
            &fixture.store,
            &revive,
            now,
            &layer2_core::now_rfc3339()
        )
        .await
        .unwrap(),
        Confirmed::Applied(()),
    );
    let active = fixture
        .store
        .get_sandbox(&fixture.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.runtime.unwrap().runtime_version, TARGET);
    fixture.drop().await;
}
