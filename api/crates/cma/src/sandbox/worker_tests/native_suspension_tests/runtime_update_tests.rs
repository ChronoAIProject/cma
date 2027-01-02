use super::*;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::complete_c1b_retained_revive;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::Agent;

#[path = "runtime_update_reopen_refusal_tests.rs"]
mod reopen_refusal;
pub(crate) use reopen_refusal::exercise_runtime_update_reopen_http;

#[path = "runtime_update_reopen_release_race.rs"]
mod release_race;
impl MongoSandboxStore {
    pub(crate) async fn pause_and_revive_setup_fixture(
        self: &Arc<Self>,
        client: &mongodb::Client,
        database: &str,
        active: &Sandbox,
        agent: &Agent,
    ) -> Sandbox {
        let custody = Arc::new(Self::retained_revive_fixture_custody(client, database).await);
        self.seed_image_update_custody(active, &custody).await;
        let runtime =
            worker_fixture::MigrationRuntime::new(self.clone(), custody, active, agent).await;
        let (paused, pause) = runtime.pause(active).await;
        let revive = self
            .admit_updated_sandbox_revive_fixture(
                &paused,
                &pause.lease.owner_member,
                pause.owner_epoch,
            )
            .await;
        runtime.accept_batch_reply();
        runtime.revive(&revive).await
    }
}

pub(super) mod worker_fixture {
    // Add a shared driver around the existing provider and routed effects.
    include!("runtime_update_worker_tests.rs");

    pub(in crate::sandbox::worker_tests::native_suspension_tests) struct MigrationRuntime {
        adapter: Arc<UpdateRuntime>,
        worker: Arc<SandboxWorker>,
        store: Arc<MongoSandboxStore>,
        custody: Arc<MongoSandboxCredentialStore>,
        effects: UpdateEffects,
    }

    impl MigrationRuntime {
        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn new(
            store: Arc<MongoSandboxStore>,
            custody: Arc<MongoSandboxCredentialStore>,
            sandbox: &Sandbox,
            agent: &Agent,
        ) -> Self {
            let adapter = Arc::new(UpdateRuntime::new(sandbox, agent, false));
            Box::pin(Self::attach(store, custody, adapter)).await
        }

        async fn attach(
            store: Arc<MongoSandboxStore>,
            custody: Arc<MongoSandboxCredentialStore>,
            adapter: Arc<UpdateRuntime>,
        ) -> Self {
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
            Self {
                adapter,
                worker,
                store,
                custody,
                effects,
            }
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn restart(
            &self,
        ) -> Self {
            Box::pin(Self::attach(
                self.store.clone(),
                self.custody.clone(),
                self.adapter.clone(),
            ))
            .await
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn lose_launch_reply(&self) {
            self.adapter.lose_next_upgrade_reply();
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn accept_batch_reply(&self) {
            self.adapter.accept_next_batch_reply();
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn hold_launch(
            &self,
            hold: bool,
        ) {
            self.adapter.hold_upgrade.store(hold, Ordering::SeqCst);
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn refuse_status(
            &self,
            refuse: bool,
        ) {
            self.adapter.refuse_status.store(refuse, Ordering::SeqCst);
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn allow_rollback(&self) {
            self.adapter.allow_fence.store(true, Ordering::SeqCst);
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn topology(
            &self,
        ) -> impl Eq + std::fmt::Debug {
            self.adapter.topology()
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) fn mutations(
            &self,
        ) -> (usize, usize, usize, usize) {
            self.adapter.mutations()
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn pause(
            &self,
            active: &Sandbox,
        ) -> (Sandbox, OperationContext) {
            let pause = self.store.admit_updated_sandbox_pause_fixture(active).await;
            let pausing = self.store.get_sandbox(&active.id).await.unwrap().unwrap();
            assert_eq!(pausing.status, SandboxStatus::Pausing);
            assert_eq!(pausing.in_flight_operation(), Some(&pause.lease));
            let reply = Box::pin(in_fixture_placement(
                &self.store,
                &pause,
                self.worker.execute_retained_pause(&self.store, &pause),
            ))
            .await
            .unwrap_or_else(|_| panic!("the fixture runtime must accept retained Pause"));
            assert_eq!(
                self.worker.publish_admitted_pause(
                    &self.store, &pause, reply, &layer2_core::now_rfc3339(),
                ).await.unwrap(),
                Confirmed::Applied(()),
            );
            let paused = self.store.get_sandbox(&active.id).await.unwrap().unwrap();
            assert_eq!(paused.status, SandboxStatus::Paused);
            (paused, pause)
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn revive(
            &self,
            revive: &OperationContext,
        ) -> Sandbox {
            let receipt = Box::pin(retained_fixture_scope(
                &self.store,
                revive,
                "2",
                self.worker
                    .execute_retained_revive(&self.store, revive, None, &self.custody),
            ))
            .await
            .unwrap_or_else(|_| panic!("the retained runtime must reopen"));
            let now = self
                .store
                .sandbox_phases("reviving")
                .server_time_ms()
                .await
                .unwrap();
            assert_eq!(
                receipt
                    .publish(&self.store, revive, now, &layer2_core::now_rfc3339())
                    .await
                    .unwrap(),
                Confirmed::Applied(()),
            );
            self.store
                .get_sandbox(&revive.sandbox_id)
                .await
                .unwrap()
                .unwrap()
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn update(
            &self,
            claim: &OperationContext,
        ) -> Outcome {
            Box::pin(execute_fixture_update(
                &self.worker,
                &self.store,
                claim,
                &self.effects,
            ))
            .await
            .unwrap()
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn assert_rollback_refuses_wrong_child_operation(
            &self,
            db: &mongodb::Database,
            ctx: &OperationContext,
            child: &Agent,
        ) {
            use mongodb::bson::{doc, Document};

            let (proof, receipt) = Box::pin(in_fixture_placement(
                &self.store,
                ctx,
                self.effects.fence_and_confirm(ctx),
            ))
            .await
            .unwrap()
            .expect("the anchored boot returned a rollback receipt");
            assert!(matches!(&receipt, ImageUpdateRollbackReceipt::Reopened(_)));

            let sandboxes = db.collection::<Document>("sandboxes");
            let sandbox_id = doc! {"_id": ctx.sandbox_id.as_str()};
            let parent = sandboxes
                .find_one(sandbox_id.clone())
                .await
                .unwrap()
                .unwrap();
            let agents = db.collection::<Document>("agents");
            let child_id = doc! {"_id": child.id.as_str()};
            let original = agents.find_one(child_id.clone()).await.unwrap().unwrap();
            let mut other_lease = child.operation_lease().unwrap().clone();
            other_lease.op_id = "fixture-unrelated-image-update".into();
            assert_ne!(other_lease.op_id, ctx.lease.op_id);
            let switched = agents
                .update_one(
                    child_id.clone(),
                    doc! {"$set": {"op_lease.op_id": &other_lease.op_id}},
                )
                .await
                .unwrap();
            assert_eq!(switched.modified_count, 1);
            let current = self.store.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(current.operation_lease(), Some(&other_lease));
            assert_eq!(current.status, child.status);
            assert_eq!(current.revision, child.revision);
            assert_eq!(current.conversation, child.conversation);
            let wrong_child = agents.find_one(child_id.clone()).await.unwrap().unwrap();

            let result = self
                .effects
                .commit_phase_r(ctx, proof, receipt, RollbackCause::EffectRefused)
                .await;
            assert!(
                matches!(result, Err(SandboxStoreError::Conflict)),
                "expected Conflict for the unrelated child operation, got {result:?}"
            );
            assert_eq!(sandboxes.find_one(sandbox_id).await.unwrap(), Some(parent));
            assert_eq!(
                agents.find_one(child_id.clone()).await.unwrap(),
                Some(wrong_child)
            );
            let restored = agents
                .update_one(
                    child_id.clone(),
                    doc! {"$set": {"op_lease.op_id": &ctx.lease.op_id}},
                )
                .await
                .unwrap();
            assert_eq!(restored.modified_count, 1);
            assert_eq!(agents.find_one(child_id).await.unwrap(), Some(original));
        }

        pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn retry(
            &self,
            claim: &OperationContext,
        ) -> OperationContext {
            wait_for_retry(&self.store, claim).await
        }
    }
}

mod b4_mongo_contracts {
    use super::worker_fixture;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack() {
        worker_fixture::run(false, false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn managed_desktop_update_reopens_original_conversation_on_same_pvc_after_lost_ack() {
        Box::pin(worker_fixture::run(true, false)).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_rejects_a_moved_cursor_and_fences_terminal_refusal_after_release_promotion(
    ) {
        worker_fixture::run(false, true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn image_update_replays_exact_launch_before_or_after_provider_application() {
        worker_fixture::replay_launch_after_takeover().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_rollback_anchor_without_permit_parks_the_stopped_target() {
        worker_fixture::run_expired_anchor(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_rollback_anchor_with_unapplied_permit_parks_the_stopped_target() {
        worker_fixture::run_expired_anchor(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_rollback_refreshes_target_suspend_after_takeover() {
        worker_fixture::run_target_suspend_permit_refresh().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn image_update_refuses_park_after_the_held_reservation_changes() {
        worker_fixture::run_displaced_park_reservation().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_assignment_refusal_fences_immediately_while_unavailable_retries() {
        worker_fixture::run_assignment_refusal_and_transient_retry().await;
    }
}

/// Paused -> Op 7 -> automatic Op 8 through the production publication path.
mod followup_mongo_contracts {
    use super::worker_fixture;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn paused_update_revives_original_image_then_publishes_target_without_owner_retry() {
        worker_fixture::run_paused_followup(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn paused_update_target_refusal_restores_the_revived_rollback_image() {
        worker_fixture::run_paused_followup(true).await;
    }
}

const TARGET: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_transition_worker_never_suspends_a_restarted_predecessor() {
    use crate::sandbox::funding::NoopFundingAdapter;
    use crate::sandbox::native_image_update::NativeImageUpdate;
    use crate::sandbox::scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver};
    use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::store::runtime_canary::CanaryPolicy;
    use crate::store::sandbox_maintenance::retained_transition::{
        RetainedRuntimeGrant, RetainedRuntimeGrantPolicy,
    };
    use layer2_core::sandbox::RetainedRuntimeTransitionRequest;
    use layer3_adapter::RetainedStartupPolicyControl;
    use mongodb::bson::{doc, DateTime, Document};

    let (client, name, store) = database().await;
    let db = client.database(&name);
    let store = Arc::new(store);
    store.install_sandbox_admission_routing_fixture().unwrap();
    let paused = store
        .seed_retained_paused_sandbox("sbx-restarted-predecessor")
        .await;
    let binding = paused.retained_runtime_binding().unwrap();
    let request =
        crate::sandbox::runtime_attachment::retained_runtime_request(&paused, binding, "test")
            .unwrap();
    let home = request.spec.home_volume.as_ref().unwrap();
    let adapter = Arc::new(RestartedPredecessor {
        request: request.clone(),
        stopped: layer3_adapter::RetainedStartupPolicyPredecessor {
            uid: home
                .receipt
                .native_authority
                .as_ref()
                .unwrap()
                .sandbox_uid
                .clone(),
            resource_version: "17".into(),
            request_sha256: "a".repeat(64),
            home_identity: home.identity().unwrap(),
            image: binding.runtime_version.clone(),
            generation: request.generation,
            journal_recovery: false,
        },
        boot: Mutex::new(None),
        inspections: AtomicUsize::new(0),
    });
    let predecessor = adapter
        .inspect_retained_startup_policy(&request)
        .await
        .unwrap();
    let grant = RetainedRuntimeGrant {
        request: RetainedRuntimeTransitionRequest {
            sandbox_id: paused.id.clone(),
            owner: paused.owner.clone(),
            expected_revision: paused.revision,
            grant_id: uuid::Uuid::new_v4().simple().to_string(),
            policy_revision: 1,
            target_image: predecessor.image.clone(),
            target_config_digest: format!("sha256:{}", "c".repeat(64)),
            journal_recovery: true,
            predecessor,
        },
        release_key: "fixture-retained-release".into(),
        catalog_sha256: "c".repeat(64),
        owner_scope_sha256: "d".repeat(64),
        issued_by: SubjectId("fixture-operator".into()),
        consent_sha256: "e".repeat(64),
        custody_sha256: "f".repeat(64),
        expires_at: DateTime::from_millis(DateTime::now().timestamp_millis() + 120_000),
        receipt: None,
        aborted_at: None,
    };
    CanaryPolicy::configure_retained(
        &db,
        0,
        true,
        grant.catalog_sha256.clone(),
        grant.owner_scope_sha256.clone(),
    )
    .await
    .unwrap();
    store
        .issue_retained_runtime_grant(&db, &grant)
        .await
        .unwrap();
    let receipt = store
        .redeem_retained_runtime_grant(
            &db,
            grant.request.clone(),
            Some(RetainedRuntimeGrantPolicy {
                release_key: &grant.release_key,
                catalog_sha256: &grant.catalog_sha256,
                owner_scope_sha256: &grant.owner_scope_sha256,
                target_image: &grant.request.target_image,
                target_config_digest: &grant.request.target_config_digest,
            }),
        )
        .await
        .unwrap();
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let admission = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admission.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(admission.lease.phase, OpExecPhase::Executing);
    assert_eq!(admission.lease.op_id, receipt.operation_id);

    let rows = db.collection::<Document>("sandboxes");
    let filter = doc! {"_id": paused.id.as_str()};
    let admitted = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let boot = "b".repeat(32);
    assert_ne!(binding.boot_id.as_deref(), Some(boot.as_str()));
    *adapter.boot.lock().unwrap() = Some(boot.clone());
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = RetainedSandboxEffects {
        worker: Arc::downgrade(&worker),
        store: store.clone(),
        managed_credentials: None,
        credential_store: custody.clone(),
        image_update: NativeImageUpdate::new(
            store.clone(),
            adapter.clone(),
            Arc::new(NoopFundingAdapter),
            Harness::new(Vec::new(), 0, Duration::from_secs(60))
                .await
                .credentials,
            custody,
            "test".into(),
        ),
    };
    worker
        .install_scoped_operations(
            store.clone(),
            SandboxReceiver(Arc::new(RestartedPredecessorReceiver)),
            effects,
        )
        .unwrap();
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 0);

    assert_eq!(adapter.inspections.load(Ordering::SeqCst), 2);
    assert_eq!(adapter.request, request);
    assert_eq!(*adapter.boot.lock().unwrap(), Some(boot));
    assert_eq!(rows.find_one(filter).await.unwrap(), Some(admitted));
    let pending = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(
        pending.admitted_retained_runtime_transition(),
        Some(&receipt)
    );
    assert_eq!(pending.in_flight_operation(), Some(&admission.lease));
    assert!(pending.runtime.is_none());
    assert!(pending.lifecycle.runtime_provision.is_none());
    assert_eq!(pending.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        pending.lifecycle.suspended_runtime,
        paused.lifecycle.suspended_runtime
    );
    assert_eq!(
        store
            .redeem_retained_runtime_grant(&db, grant.request, None)
            .await
            .unwrap(),
        receipt
    );
    db.drop().await.unwrap();
}

struct RestartedPredecessorReceiver;

#[async_trait::async_trait]
impl crate::sandbox::worker::SandboxReceiverCustody for RestartedPredecessorReceiver {
    async fn confirm_operation(
        &self,
        _: &layer2_core::agent_ownership::WorkScope<'_>,
        _: &crate::sandbox::worker::fenced_timeout::OperationContext,
    ) -> Result<Option<crate::agent_manager::takeover::SandboxOperationAuthority>, SandboxStoreError>
    {
        Ok(None)
    }
}

struct RestartedPredecessor {
    request: layer3_adapter::RuntimeAdoptionRequest,
    stopped: layer3_adapter::RetainedStartupPolicyPredecessor,
    boot: Mutex<Option<String>>,
    inspections: AtomicUsize,
}

#[async_trait::async_trait]
impl SandboxAdapter for RestartedPredecessor {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    fn retained_startup_policy(&self) -> Option<&dyn layer3_adapter::RetainedStartupPolicyControl> {
        Some(self)
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("the running replacement must not be provisioned")
    }

    async fn resources(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("the running replacement must not enter an operation")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("the running replacement must not be deleted")
    }

    async fn teardown_retained_runtime(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("the running replacement's retained Home must not be deleted")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("the running replacement must not reopen an Agent")
    }

    async fn prepare_runtime_transition(
        &self,
        _: &layer3_adapter::RuntimeAdoptionRequest,
        _: &str,
        _: layer3_adapter::RuntimeTransitionAction,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeTransitionPermit> {
        panic!("the running replacement must not reserve Suspend or Resume")
    }

    async fn suspend_runtime_with_permit(
        &self,
        _: &layer3_adapter::RuntimeAdoptionRequest,
        _: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        panic!("the running replacement must not be suspended")
    }

    async fn resume_runtime_with_permit(
        &self,
        _: &layer3_adapter::RuntimeAdoptionRequest,
        _: &layer3_adapter::RuntimeProvisionRequest,
        _: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("the running replacement must not be resumed")
    }
}

#[async_trait::async_trait]
impl layer3_adapter::RetainedStartupPolicyControl for RestartedPredecessor {
    async fn inspect_retained_startup_policy(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<layer3_adapter::RetainedStartupPolicyPredecessor> {
        assert_eq!(request, &self.request);
        self.inspections.fetch_add(1, Ordering::SeqCst);
        if self.boot.lock().unwrap().is_some() {
            return Err(layer3_adapter::AdapterError::Rejected(
                "provider has a running boot".into(),
            ));
        }
        Ok(self.stopped.clone())
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        _: &layer3_adapter::RuntimeAdoptionRequest,
        _: &layer3_adapter::RuntimeProvisionRequest,
        _: &layer3_adapter::RetainedStartupPolicyUpgrade<'_>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("the running replacement must not be upgraded")
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &layer3_adapter::RetainedStartupPolicyReadback<'_>,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStartupPolicyObservation> {
        panic!("no upgrade was dispatched")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_from_paused_revives_the_original_image_before_admitting_the_target() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let (paused, reviving, revive) = store.seed_paused_image_update_fixture(TARGET).await;
    let original = paused.retained_runtime_binding().unwrap();
    assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(revive.lease.phase, OpExecPhase::Executing);
    assert_eq!(reviving.pending_followup_update(), Some(TARGET));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    assert_eq!(reviving.retained_runtime_binding(), Some(original));
    assert!(reviving.runtime.is_none());

    // Publishing Op 7 commits Active and then admits Op 8 in its own
    // transaction; the owner never has to request the target again.
    let rotating = complete_c1b_retained_revive(store.clone(), &revive, &reviving).await;
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let update = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .expect("Op 7 publication must admit the retained target");
    assert_eq!(update.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(update.lease.phase, OpExecPhase::Executing);
    assert_eq!(update.lease.owner_member, revive.lease.owner_member);
    assert_ne!(update.lease.op_id, revive.lease.op_id);
    assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
    let (persisted, target) = store
        .read_image_update_target(&update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted, rotating);
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.in_flight_operation(), Some(&update.lease));
    assert_eq!(rotating.lifecycle.home, paused.lifecycle.home);
    assert_eq!(rotating.profile, paused.profile);
    assert_eq!(rotating.pending_followup_update(), None);
    assert_eq!(target.target_image, TARGET);
    let revived = &target.original;
    assert_eq!(rotating.runtime.as_ref(), Some(revived));
    assert_eq!(revived.runtime_version, original.runtime_version);
    assert_eq!(revived.runtime_id, original.runtime_id);
    assert_ne!(revived.boot_id, original.boot_id);
    assert_eq!(
        revived.provision_generation,
        Some(revive.runtime_generation)
    );
    assert_eq!(target.generation, revive.runtime_generation + 1);
    assert_eq!(
        rotating.lifecycle.rollback_image.as_deref(),
        Some(original.runtime_version.as_str())
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_revive_timeout_discards_followup_and_preserves_the_retained_home() {
    MongoSandboxStore::exercise_first_image_update_leg_timeout().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_refusal_fences_target_before_restoring_original_image_authority() {
    MongoSandboxStore::exercise_image_update_late_target_callback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_takeover_preserves_target_and_original_home() {
    let (client, name, store) = database().await;
    let (active, admitted) = store.seed_active_image_update_fixture(TARGET).await;
    let (before, target) = store
        .read_image_update_target(&admitted)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&before, &admitted)
        .await;
    let successor = store.take_over_image_update_fixture(&admitted).await;
    assert_eq!(successor.keys(), admitted.keys());
    assert_eq!(successor.lease.op_id, admitted.lease.op_id);
    assert_eq!(successor.lease.phase, OpExecPhase::Executing);
    assert_eq!(
        successor.lease.deadline_at_ms,
        admitted.lease.deadline_at_ms
    );
    assert_eq!(successor.runtime_generation, admitted.runtime_generation);
    assert!(store
        .read_image_update_target(&admitted)
        .await
        .unwrap()
        .is_none());
    let (after, pinned) = store
        .read_image_update_target(&successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pinned, target);
    assert_eq!(pinned.target_image, TARGET);
    assert_eq!(Some(&pinned.original), active.runtime.as_ref());
    assert_eq!(after.status, SandboxStatus::Rotating);
    assert_eq!(after.runtime, before.runtime);
    assert_eq!(after.lifecycle.home, active.lifecycle.home);
    assert_eq!(after.profile, active.profile);
    assert_eq!(
        after.lifecycle.runtime_image_origin,
        active.lifecycle.runtime_image_origin
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert!(store
        .read_settled_image_update(&after)
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_same_am_image_update() {
    use crate::dependency_test_support::owner_epoch_contract::{
        assert_replacement_authorized, bind_admitted_replacement, owner, replacement,
    };

    let (client, name, store) = database().await;
    let (original, operation) = store
        .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
        .await;
    assert_eq!(operation.lease.owner_member, "fixture-member");
    let original_binding = original.runtime.as_ref().unwrap();
    let previous = owner(&original, "fixture-member", 1, original_binding);
    assert!(operation.runtime_generation > previous.runtime.generation);
    let next = replacement(
        &previous,
        operation.owner_epoch,
        operation.runtime_generation,
    );
    let next =
        bind_admitted_replacement(&store, &operation, original_binding, &previous, next).await;
    client.database(&name).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}
