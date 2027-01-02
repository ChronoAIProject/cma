use super::lifecycle_queue_tests::b3_mongo_contracts::RetainedRuntimeObservation;
use super::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::funding::{FundingError, SandboxFundingAdapter};
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, Outcome, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::SandboxCredentialCustody;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{
    SandboxCredentialSource, SandboxHomeRecovery, SandboxHomeRestore, SandboxHomeRestoreReceipt,
};
use mongodb::bson::{self, doc, Document};
use mongodb::Collection;

struct FundingRecorder(ActionLog);

#[async_trait::async_trait]
impl SandboxFundingAdapter for FundingRecorder {
    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        self.0.push("funding-coverage");
        Ok(None)
    }

    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        self.0.push("funding-settle");
        Ok(())
    }

    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        self.0.push("funding-renew");
        Ok(0)
    }
}

#[derive(Clone, Copy)]
enum Pin {
    Unfinished,
    CompletedHere,
    CompletedEarlier,
}

impl Pin {
    fn record(self, sandbox: &Sandbox, ctx: &OperationContext, at: &str) -> SandboxHomeRestore {
        let operation_id = match self {
            Self::CompletedEarlier => "fixture-previous-home-restore".into(),
            Self::Unfinished | Self::CompletedHere => ctx.lease.op_id.clone(),
        };
        let receipt = match self {
            Self::Unfinished => None,
            Self::CompletedHere | Self::CompletedEarlier => {
                let home = sandbox.retained_home_recovery().unwrap();
                Some(SandboxHomeRestoreReceipt {
                    inventory_sha256: "b".repeat(64),
                    restored_to: at.into(),
                    completed_at: at.into(),
                    home_identity: home.home_identity.clone(),
                    source_generation: home.source_generation,
                    covered_agents: vec![],
                    uncovered_agents: vec![],
                    missing_workspaces: vec![],
                    missing_worktrees: vec![],
                    removed_agent_homes: vec![],
                    removed_worktrees: vec![],
                })
            }
        };
        serde_json::from_value(serde_json::json!({
            "restore_id": "restore-example", "backup_id": "hb-example-1",
            "operation_id": operation_id, "requested_at": at,
            "requested_by": "operator-example", "key_sha256": "a".repeat(64),
            "evidence": {"kind": "gone", "observed_at": at}, "receipt": receipt
        }))
        .unwrap()
    }
}

struct ReviveFixture {
    rows: Collection<Document>,
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    harness: Harness,
    adapter: Arc<RetainedRuntimeObservation>,
    sandbox: Sandbox,
    admitted: OperationContext,
}

impl ReviveFixture {
    async fn new(database: &mongodb::Database, client: &mongodb::Client, pin: Option<Pin>) -> Self {
        let store = Arc::new(
            MongoSandboxStore::open(client, database.name())
                .await
                .unwrap(),
        );
        let custody = Arc::new(
            MongoSandboxStore::retained_revive_fixture_custody(client, database.name()).await,
        );
        let mut paused = MongoSandboxStore::retained_pause_fixture_sandbox();
        let runtime = paused.runtime.take().unwrap();
        let attachment = paused
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        paused.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: attachment.identity().unwrap(),
            source_generation: runtime.provision_generation.unwrap(),
            resume_pause: None,
        }));
        paused.lifecycle.suspended_runtime = Some(Box::new(runtime));
        paused.status = SandboxStatus::Paused;

        let key =
            ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
        let key_sha256 = key.sha256();
        paused.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key_sha256.clone(),
        };
        let authority = paused.credential.current.as_mut().unwrap();
        authority.provider_key_id = format!("provided-{key_sha256}");
        authority.provider_state_version = 1;
        authority.expires_at.clear();
        let authority = authority.clone();
        paused.validate().unwrap();
        store.create_sandbox(paused.clone()).await.unwrap();
        custody
            .insert(CredentialMaterial {
                sandbox_id: paused.id.clone(),
                owner: paused.owner.clone(),
                source: paused.credential.source.clone(),
                authority,
                value: SecretValue::new(key.expose().into()),
                github_route: None,
            })
            .await
            .unwrap();
        let at = layer2_core::now_rfc3339();
        let sandbox = store
            .admit_provided_credential_revive_fixture(&paused, &at)
            .await;
        let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
        let admitted = store
            .read_admitted_sandbox_operation(&sandbox.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(admitted.lease.op_kind, MajorOpKind::ReviveSandbox);

        let rows = database.collection::<Document>("sandboxes");
        if let Some(pin) = pin {
            let persisted = rows
                .update_one(
                    doc! { "_id": sandbox.id.as_str(), "op_lease.op_id": &admitted.lease.op_id },
                    doc! { "$set": { "record.lifecycle.home_restore":
                        bson::serialize_to_bson(&pin.record(&sandbox, &admitted, &at)).unwrap()
                    } },
                )
                .await
                .unwrap();
            assert_eq!(persisted.modified_count, 1);
        }
        let sandbox = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        let status = serde_json::from_value(serde_json::json!({
            "sandbox_id": sandbox.id.as_str(),
            "generation": admitted.runtime_generation,
            "home_identity": &sandbox.retained_home_recovery().unwrap().home_identity,
            "boot_id": "b".repeat(32),
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0
        }))
        .unwrap();
        let image = sandbox
            .retained_runtime_binding()
            .unwrap()
            .runtime_version
            .clone();
        let adapter = Arc::new(RetainedRuntimeObservation::observing_reopen(status, image));
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        Self {
            rows,
            store,
            custody,
            harness,
            adapter,
            sandbox,
            admitted,
        }
    }

    async fn execute(&self, ctx: &OperationContext) -> (Outcome, i64) {
        let worker = SandboxWorker::new_with_funding(
            self.harness.worker_dependencies(
                self.store.clone(),
                self.adapter.clone(),
                self.harness.credentials.clone(),
            ),
            SandboxWorkerConfig::new(
                &ctx.lease.owner_member,
                "test",
                runtime_image(),
                self.harness.policy.clone(),
            ),
            Arc::new(FundingRecorder(self.harness.actions.clone())),
        );
        let now_ms = self
            .store
            .sandbox_phases(SandboxStatus::Reviving.as_str())
            .server_time_ms()
            .await
            .unwrap();
        let effects = RetainedSandboxEffects {
            worker: Arc::downgrade(&worker),
            store: self.store.clone(),
            managed_credentials: None,
            credential_store: self.custody.clone(),
            image_update: NativeImageUpdate::new(
                self.store.clone(),
                self.adapter.clone(),
                Arc::new(crate::sandbox::funding::NoopFundingAdapter),
                self.harness.credentials.clone(),
                self.custody.clone(),
                "test".into(),
            ),
        };
        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            retained_fixture_scope(
                &self.store,
                ctx,
                "fixture-version",
                worker.execute_admitted(&self.store, ctx, &effects),
            ),
        )
        .await
        .expect("restore pin checks must finish without waiting for provider effects")
        .unwrap();
        (outcome, now_ms)
    }

    async fn readback(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.sandbox.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn persisted_row(&self) -> Document {
        self.rows
            .find_one(doc! { "_id": self.sandbox.id.as_str() })
            .await
            .unwrap()
            .unwrap()
    }

    async fn install_restore_pin(
        &self,
        pin: Pin,
        ctx: &OperationContext,
        at: &str,
    ) -> SandboxHomeRestore {
        let restore = pin.record(&self.sandbox, ctx, at);
        let result = self
            .rows
            .update_one(
                doc! {
                    "_id": ctx.sandbox_id.as_str(),
                    "op_lease.op_id": &ctx.lease.op_id,
                    "op_lease.op_fence": i64::try_from(ctx.lease.op_fence).unwrap(),
                    "record.lifecycle.home_restore": {"$exists": false},
                },
                doc! {"$set": {"record.lifecycle.home_restore": bson::serialize_to_bson(&restore).unwrap()}},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        restore
    }

    async fn read_when_due(&self) -> OperationContext {
        let id = &self.sandbox.id;
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if let Some(claim) = self
                    .store
                    .read_admitted_sandbox_operation(id, shard)
                    .await
                    .unwrap()
                {
                    break claim;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Op 7 must be eligible at its persisted retry time")
    }
}

async fn database() -> (mongodb::Client, mongodb::Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must name a disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("b3b_home_restore_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    (client, database)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn home_restore_pin_waits_before_revive_execution_and_rollback_effects() {
    for pin in [Pin::Unfinished, Pin::CompletedHere] {
        let (client, database) = database().await;
        let fixture = ReviveFixture::new(&database, &client, Some(pin)).await;
        let original = &fixture.admitted;
        let shard = layer2_core::sandbox_shard_id(original.sandbox_id.as_str());
        let exhausted = layer2_core::sandbox::work_retry::WORK_RETRY_BUDGET + 1;
        let seeded = fixture
            .rows
            .update_one(
                doc! { "_id": original.sandbox_id.as_str(), "op_lease.op_id": &original.lease.op_id },
                doc! { "$set": { "op_attempt": i64::from(exhausted) } },
            )
            .await
            .unwrap();
        assert_eq!(seeded.modified_count, 1);
        let mut ctx = fixture
            .store
            .read_admitted_sandbox_operation(&original.sandbox_id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease, original.lease);
        assert_eq!(ctx.attempt, exhausted);
        let actions = fixture.harness.actions.snapshot();
        let original_events = fixture
            .store
            .sandbox_events(&ctx.sandbox_id, 0, 100)
            .await
            .unwrap();
        let original_record = fixture.persisted_row().await;
        let mut ready_at = 0;
        for attempt in (exhausted + 1)..=(exhausted + 2) {
            let (outcome, started_at_ms) = fixture.execute(&ctx).await;
            assert_eq!(outcome, Outcome::RetryScheduled);
            let waited = fixture.readback().await;
            assert_eq!(waited.status, SandboxStatus::Reviving);
            assert_eq!(waited.lifecycle, fixture.sandbox.lifecycle);
            assert_eq!(waited.runtime, fixture.sandbox.runtime);
            assert_eq!(waited.credential, fixture.sandbox.credential);
            assert_eq!(waited.operation_lease(), Some(&ctx.lease));
            assert_eq!(fixture.harness.actions.snapshot(), actions);
            fixture.adapter.assert_no_runtime_work();
            assert_eq!(
                fixture
                    .store
                    .sandbox_events(&ctx.sandbox_id, 0, 100)
                    .await
                    .unwrap(),
                original_events
            );
            let row = fixture.persisted_row().await;
            for field in ["op_runtime_transition_permit", "op_revive_dispatch"] {
                assert_eq!(row.get(field), original_record.get(field), "{field}");
            }
            ready_at = row.get_i64("op_retry_at_ms").unwrap();
            assert!(started_at_ms < ready_at && ready_at <= ctx.lease.deadline_at_ms);
            assert_eq!(row.get_i64("op_attempt").unwrap(), i64::from(attempt));
            if attempt == exhausted + 2 {
                ctx.attempt = attempt;
                break;
            }
            let next = fixture.read_when_due().await;
            assert_eq!(next.lease, ctx.lease);
            assert_eq!(next.attempt, attempt);
            ctx = next;
        }

        let phases = fixture
            .store
            .sandbox_phases(SandboxStatus::Reviving.as_str());
        assert_eq!(
            phases
                .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::EffectRefused)
        );
        // Entering R1 preserves the pending wake. The same discovery query
        // used by the scheduler must withhold the claim before that instant.
        let routing = DispatchRouting::fixture();
        let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        assert!(fixture
            .store
            .due_sandbox_operations(&scope, ready_at - 1, None, 1)
            .await
            .unwrap()
            .candidates
            .is_empty());
        let due = fixture
            .store
            .due_sandbox_operations(&scope, ready_at, None, 1)
            .await
            .unwrap();
        let [candidate] = due.candidates.as_slice() else {
            panic!("the first due rollback sweep must discover the pinned Op 7");
        };
        assert_eq!(candidate.id, ctx.sandbox_id);
        assert_eq!(candidate.shard_id, shard);
        let rollback = fixture.read_when_due().await;
        assert_eq!(
            rollback.lease.phase,
            layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback
        );
        let waiting = fixture.readback().await;
        let before_rollback = fixture.persisted_row().await;
        assert_eq!(before_rollback.get_i64("op_retry_at_ms").unwrap(), ready_at);
        for _ in 0..2 {
            let due = fixture.read_when_due().await;
            assert_eq!(due, rollback);
            assert_eq!(fixture.execute(&due).await.0, Outcome::AwaitingQuiescence);
            assert_eq!(fixture.readback().await, waiting);
            assert_eq!(fixture.harness.actions.snapshot(), actions);
            fixture.adapter.assert_no_runtime_work();
            assert_eq!(fixture.persisted_row().await, before_rollback);
            assert_eq!(
                fixture
                    .store
                    .sandbox_events(&ctx.sandbox_id, 0, 100)
                    .await
                    .unwrap(),
                original_events
            );
        }
        database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restore_pin_after_confirmed_absence_fences_revive_rollback_publication() {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::SandboxEventKind;

    for pin in [Pin::Unfinished, Pin::CompletedHere, Pin::CompletedEarlier] {
        let (client, database) = database().await;
        let fixture = ReviveFixture::new(&database, &client, None).await;
        let cause = RollbackCause::EffectRefused;
        let phases = fixture.store.sandbox_phases("reviving");
        assert_eq!(
            phases
                .mark_fencing_rollback(&fixture.admitted, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        let rollback = fixture.read_when_due().await;
        assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
        let current = fixture.readback().await;
        let worker = retained_worker(fixture.store.clone(), fixture.adapter.clone()).await;
        fixture.adapter.confirm_compute_absence();
        let receipt = tokio::time::timeout(
            Duration::from_secs(4),
            retained_fixture_scope(
                &fixture.store,
                &rollback,
                "fixture-version",
                Box::pin(worker.fence_retained_revive_for_rollback(
                    &fixture.store,
                    &rollback,
                    &current,
                )),
            ),
        )
        .await
        .unwrap()
        .unwrap()
        .expect("the original runtime must be confirmed stopped before the restore");
        let at = layer2_core::now_rfc3339();
        let restore = fixture.install_restore_pin(pin, &rollback, &at).await;
        let before = fixture.persisted_row().await;
        let events = fixture
            .store
            .sandbox_events(&current.id, 0, 100)
            .await
            .unwrap();
        let result = receipt
            .publish(&fixture.store, &fixture.custody, &rollback, cause, &at)
            .await
            .unwrap();
        let after = fixture.readback().await;
        let after_events = fixture
            .store
            .sandbox_events(&current.id, 0, 100)
            .await
            .unwrap();
        assert_eq!(after.lifecycle.home_restore.as_deref(), Some(&restore));
        assert_eq!(after.operation_lease(), Some(&rollback.lease));
        match pin {
            Pin::Unfinished | Pin::CompletedHere => {
                assert_eq!(result, Confirmed::Superseded);
                assert_eq!(after.status, SandboxStatus::Reviving);
                assert_eq!(fixture.persisted_row().await, before);
                assert_eq!(after_events, events);
            }
            Pin::CompletedEarlier => {
                assert_eq!(result, Confirmed::Applied(()));
                assert_eq!(after.status, SandboxStatus::Paused);
                assert_eq!(after.lifecycle.home, current.lifecycle.home);
                assert_eq!(
                    after.retained_runtime_binding(),
                    current.retained_runtime_binding()
                );
                let [terminal] = after_events.strip_prefix(events.as_slice()).unwrap() else {
                    panic!("expected one Revive rollback event");
                };
                assert_eq!(
                    terminal.kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Reviving,
                        to: SandboxStatus::Paused,
                    }
                );
            }
        }
        database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restore_pin_after_reopen_reply_fences_revive_publication() {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;

    let (client, database) = database().await;
    let fixture = ReviveFixture::new(&database, &client, None).await;
    let worker = retained_worker(fixture.store.clone(), fixture.adapter.clone()).await;
    let ctx = &fixture.admitted;
    let receipt = Box::pin(retained_fixture_scope(
        &fixture.store,
        ctx,
        "fixture-version",
        Box::pin(worker.execute_retained_revive(&fixture.store, ctx, None, &fixture.custody)),
    ))
    .await
    .unwrap_or_else(|_| panic!("the original Revive must receive a confirmed Reopen reply"));
    assert_eq!(fixture.adapter.reopen_calls(), 1);

    let now = fixture
        .store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let restore = fixture.install_restore_pin(Pin::Unfinished, ctx, &at).await;
    let before = fixture.persisted_row().await;
    let events = fixture
        .store
        .sandbox_events(&ctx.sandbox_id, 0, 100)
        .await
        .unwrap();

    assert_eq!(
        Box::pin(receipt.publish(&fixture.store, ctx, now, &at))
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    let result = fixture.readback().await;
    assert_eq!(result.status, SandboxStatus::Reviving);
    assert_eq!(result.lifecycle.home_restore.as_deref(), Some(&restore));
    assert_eq!(fixture.persisted_row().await, before);
    assert_eq!(
        fixture
            .store
            .sandbox_events(&ctx.sandbox_id, 0, 100)
            .await
            .unwrap(),
        events
    );
    assert_eq!(fixture.adapter.reopen_calls(), 1);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ordinary_revive_without_a_pin_continues() {
    verify_revive_publishes(None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn receipt_waits_for_its_own_operation_but_does_not_block_a_later_ordinary_revive() {
    let (client, database) = database().await;
    let fixture = ReviveFixture::new(&database, &client, Some(Pin::CompletedHere)).await;
    assert_eq!(
        fixture.execute(&fixture.admitted).await.0,
        Outcome::RetryScheduled
    );
    let waiting = fixture.readback().await;
    assert_eq!(waiting.status, SandboxStatus::Reviving);
    assert_eq!(waiting.lifecycle, fixture.sandbox.lifecycle);
    fixture.adapter.assert_no_runtime_work();
    database.drop().await.unwrap();

    verify_revive_publishes(Some(Pin::CompletedEarlier)).await;
}

async fn verify_revive_publishes(pin: Option<Pin>) {
    let (client, database) = database().await;
    let fixture = ReviveFixture::new(&database, &client, pin).await;
    assert_eq!(
        fixture.execute(&fixture.admitted).await.0,
        Outcome::Published
    );
    let active = fixture.readback().await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.lifecycle.home_restore,
        fixture.sandbox.lifecycle.home_restore
    );
    assert_eq!(fixture.adapter.reopen_calls(), 1);
    assert_eq!(fixture.harness.actions.snapshot(), ["funding-coverage"]);
    database.drop().await.unwrap();
}
