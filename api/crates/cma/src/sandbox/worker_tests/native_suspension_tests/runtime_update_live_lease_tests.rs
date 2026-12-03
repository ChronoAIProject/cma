//! Op 8 and Op 7 authorize the reopen batch with renewed custody. Each slow
//! effect below outlasts the expiry admitted with its context. Renewal in the
//! record keeps the same operation live, and a lease without that renewal
//! must fail closed as lost custody, before any reopen is dispatched.

use super::provider::{BootHook, UpdateRuntime};
use super::*;
use crate::sandbox::worker::SandboxWorkerDependencies;
use crate::sandbox::worker_tests::{MemoryCredentials, WorkspaceRecorder};
use crate::sandbox::LiveAgentRegistry;
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};
use mongodb::Collection;

/// Custody remaining at admission. Each slow effect outlasts it.
const ADMITTED_MS: i64 = 1_500;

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
        let (client, db, store) = database().await;
        let store = Arc::new(store);
        let (sandbox, update) = store
            .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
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

    /// Shorten the admitted custody in the record and in the caller's
    /// context alike, so that the next slow effect outlasts it.
    async fn admit_briefly(&self, ctx: &OperationContext) -> OperationContext {
        let mut brief = ctx.clone();
        brief.lease.lease_until_ms = server_ms(&self.store).await + ADMITTED_MS;
        set_lease_until(&self.rows, &self.sandbox.id, brief.lease.lease_until_ms).await;
        brief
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

    /// Publish Op 8 and Pause, then admit Revive on the updated image.
    async fn paused_revive(&self) -> OperationContext {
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
        let active = self.store.get_sandbox(&self.sandbox.id).await.unwrap().unwrap();
        let pause = self.store.admit_updated_sandbox_pause_fixture(&active).await;
        let reply = Box::pin(in_fixture_placement(
            &self.store,
            &pause,
            self.worker.execute_retained_pause(&self.store, &pause),
        ))
        .await
        .unwrap_or_else(|_| panic!("the updated runtime must accept retained Pause"));
        assert_eq!(
            self.worker
                .publish_admitted_pause(&self.store, &pause, reply, &layer2_core::now_rfc3339())
                .await
                .unwrap(),
            Confirmed::Applied(()),
        );
        let paused = self.store.get_sandbox(&self.sandbox.id).await.unwrap().unwrap();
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
    store.sandbox_phases("rotating").server_time_ms().await.unwrap()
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
    let fixture = Fixture::new().await;
    let revive = fixture.paused_revive().await;
    let revive = fixture.admit_briefly(&revive).await;
    let (worker, credentials) =
        restore_held_worker(fixture.store.clone(), fixture.adapter.clone()).await;
    credentials.during_next_restore(fixture.outlast(&revive, true));
    let receipt = Box::pin(retained_fixture_scope(
        &fixture.store,
        &revive,
        "2",
        worker.execute_retained_revive(&fixture.store, &revive, None, &fixture.custody),
    ))
    .await
    .unwrap_or_else(|error| panic!("renewed custody must reopen: {error:?}"));
    let now = server_ms(&fixture.store).await;
    assert_eq!(
        receipt
            .publish(&fixture.store, &revive, now, &layer2_core::now_rfc3339())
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
    let fixture = Fixture::new().await;
    let revive = fixture.paused_revive().await;
    let revive = fixture.admit_briefly(&revive).await;
    let before = fixture.adapter.mutations();
    fixture
        .adapter
        .during_next_boot(fixture.outlast(&revive, false));
    let result = Box::pin(retained_fixture_scope(
        &fixture.store,
        &revive,
        "2",
        fixture
            .worker
            .execute_retained_revive(&fixture.store, &revive, None, &fixture.custody),
    ))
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
