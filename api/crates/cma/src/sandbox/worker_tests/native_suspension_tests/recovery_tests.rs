use super::nonexecuting_recovery_tests::fenced_native::FencedNativeFixture;
use super::*;
use layer2_core::sandbox::store::{
    SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
};

pub(super) async fn active_fixture() -> (Fixture, Sandbox, SystemTime) {
    let mut fixture = Fixture::new().await;
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    fixture.harness.adapter = fixture.adapter(&runtime_image());
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    (fixture, active, now)
}

pub(super) async fn reconcile(fixture: &Fixture, now: SystemTime) {
    SandboxReconciler::new(
        fixture.harness.store.clone(),
        fixture.adapter(&runtime_image()),
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
}

pub(super) async fn after_durable_boundary(sandbox: &Sandbox) -> SystemTime {
    let durable = stamp_time(&sandbox.updated_at);
    if let Ok(delay) = durable
        .duration_since(SystemTime::now())
        .map(|delay| delay + Duration::from_millis(10))
    {
        tokio::time::sleep(delay).await;
    }
    SystemTime::now()
}

pub(super) async fn stage_recovery_fixture_claim(
    database: &mongodb::Database,
    store: &crate::store::MongoSandboxStore,
    recovering: &Sandbox,
    expired: bool,
) -> crate::sandbox::worker::fenced_timeout::OperationContext {
    use crate::sandbox::worker::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
    use mongodb::bson::{doc, Document};

    let shard = layer2_core::sandbox_shard_id(recovering.id.as_str());
    let recovered = recovering.in_flight_operation().unwrap();
    assert_eq!(recovered.op_kind, MajorOpKind::ReviveSandbox);
    let home = recovering.lifecycle.home.as_ref().unwrap();
    let original_claim = home.native_pool.as_ref().unwrap().claim.as_ref().unwrap();
    let target = QuiescenceTarget::Allocation {
        allocation_id: recovering.id.to_string(),
        claim: Some(ProviderObjectVersion {
            uid: original_claim.uid.clone(),
            resource_version: original_claim.resource_version.clone(),
        }),
        controller: None,
    };
    let source = recovering.retained_runtime_binding().unwrap();
    let generation = recovering.lifecycle.runtime_generation_high_water;
    let mut lease = recovered.clone();
    if expired {
        lease.lease_until_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap()
            - 1;
    }
    // Seed the numbered receiver projection for the historical runtime-loss
    // row. The runtime-loss transaction wrote the original operation identity.
    let changed = database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {
                "_id": recovering.id.as_str(),
                "op_lease.op_id": &recovered.op_id,
                "op_lease.op_fence": i64::try_from(recovered.op_fence).unwrap(),
            },
            doc! {"$set": {
                "shard_id": i32::from(shard),
                "owner_epoch": 1_i64,
                "runtime_image": &source.runtime_version,
                "runtime_generation": i64::try_from(generation).unwrap(),
                "op_quiescence_target": mongodb::bson::serialize_to_bson(&target).unwrap(),
                "op_lease": mongodb::bson::serialize_to_bson(&lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    let observed = store
        .read_admitted_sandbox_operation(&recovering.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.lease, lease);
    observed
}

pub(super) async fn fenced_active(image: &str) -> (FencedNativeFixture, Sandbox) {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, image)
        .await;
    assert_eq!(
        fixture
            .provider
            .backend
            .calls
            .snapshot()
            .iter()
            .filter(|call| *call == "create")
            .count(),
        1
    );
    (fixture, active)
}

pub(super) async fn fenced_step(fixture: &FencedNativeFixture, id: &SandboxId, image: &str) {
    let worker = fixture.worker(image);
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if worker.run_one(id, SystemTime::now()).await.unwrap() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the fenced operation must become due");
}

async fn fenced_drive(
    fixture: &FencedNativeFixture,
    id: &SandboxId,
    target: SandboxStatus,
    image: &str,
) -> Sandbox {
    for _ in 0..20 {
        let current = fixture.stored(id).await;
        if current.status == target {
            return current;
        }
        assert_ne!(
            current.status,
            SandboxStatus::Failed,
            "{:?}",
            current.failure
        );
        fenced_step(fixture, id, image).await;
    }
    panic!(
        "the fenced operation did not reach {target:?}: {:?}",
        fixture.stored(id).await
    );
}

pub(super) async fn fenced_open_agent(
    fixture: &mut FencedNativeFixture,
    active: &Sandbox,
    image: &str,
) -> layer2_core::sandbox::Agent {
    use layer2_core::sandbox::store::{AgentLogStore, WorktreeStore};

    fixture.provider.harness.adapter = fixture.adapter(image);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.provider.harness.adapter.as_ref(),
        active,
        "test",
    )
    .await
    .unwrap();
    let now = SystemTime::now();
    let mut agent = lifecycle_recovery_tests::prepare_agent_with_conversation(
        &fixture.provider.harness,
        active,
        now,
        1,
        Some(uuid::Uuid::new_v4().to_string()),
        None,
    )
    .await;
    let fixture_store = &fixture.provider.harness.store;
    let workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
    let worktree = fixture_store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    fixture.store.create_workspace(workspace).await.unwrap();
    fixture.store.create_worktree(worktree).await.unwrap();
    fixture
        .store
        .insert_retained_history_fixture(&mut agent, &rfc3339_at(now))
        .await;
    assert_eq!(
        fixture.store.agent_log(&agent.id, 0, 20).await.unwrap(),
        fixture_store.agent_log(&agent.id, 0, 20).await.unwrap(),
    );
    assert_eq!(
        fixture.store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    agent
}

pub(super) async fn fenced_loss(
    fixture: &FencedNativeFixture,
    active: &Sandbox,
    retain_runtime: bool,
    now: SystemTime,
) -> Sandbox {
    let request = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime,
        interruption_cause: layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable,
        observed_at: rfc3339_at(now),
    };
    assert_eq!(
        fixture.store.recover_runtime_loss(request).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled,
    );
    fixture.stored(&active.id).await
}

pub(super) async fn reserve_fenced_recovery(
    fixture: &FencedNativeFixture,
    recovering: &Sandbox,
) -> Sandbox {
    use layer2_core::sandbox::store::SandboxStore;

    let mut reserved = recovering.clone();
    let lease = reserved.in_flight_operation().unwrap().clone();
    reserved
        .verify_revive_home(reserved.retained_home_recovery().unwrap(), &lease)
        .unwrap();
    assert_eq!(
        reserved
            .reserve_lifecycle_runtime_generation(
                2,
                &lease.owner_member,
                lease.op_fence,
                layer2_core::now_rfc3339()
            )
            .unwrap(),
        2,
    );
    fixture
        .store
        .save_sandbox(recovering.revision, reserved.clone())
        .await
        .unwrap();
    assert_eq!(fixture.stored(&reserved.id).await, reserved);
    reserved
}

#[path = "fair_recovery_tests.rs"]
mod fair_recovery_tests;

#[path = "binding_opportunity_tests.rs"]
mod binding_opportunity_tests;

#[path = "binding_authority_tests.rs"]
mod binding_authority_tests;

mod k1_mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn process_loss_retains_object_home_and_conversations_across_every_worker_restart() {
        let original_image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
        let (mut fixture, active) = fenced_active(&original_image).await;
        let agent = fenced_open_agent(&mut fixture, &active, &original_image).await;
        let original = fixture.provider.backend.snapshot().await;
        fixture.provider.backend.restart_process().await;
        let now = after_durable_boundary(&active).await;
        let before_loss = fixture.stored(&active.id).await;
        let recovering = fenced_loss(&fixture, &before_loss, true, now).await;
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert!(recovering.runtime.is_none());
        assert_eq!(
            recovering.lifecycle.suspended_runtime.as_deref(),
            active.runtime.as_ref()
        );
        assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
        let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
        assert_eq!(
            interruption.cause,
            layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
        );
        assert_eq!(interruption.detected_at, rfc3339_at(now));
        assert_eq!(
            interruption.memory_limit_mib,
            active.profile.content.memory_mib
        );
        let persisted = serde_json::to_vec(&recovering).unwrap();
        assert_eq!(
            serde_json::from_slice::<Sandbox>(&persisted).unwrap(),
            recovering
        );

        fixture
            .provider
            .backend
            .lose_suspend
            .store(true, Ordering::SeqCst);
        fixture
            .provider
            .backend
            .lose_resume
            .store(true, Ordering::SeqCst);
        // The original provider applies Suspend before returning its acknowledgement.
        let source = recovering.retained_runtime_binding().unwrap();
        let request = crate::sandbox::runtime_attachment::retained_runtime_request(
            &recovering,
            source,
            "test",
        )
        .unwrap();
        let original_adapter = fixture.adapter(&original_image);
        assert!(original_adapter.suspend_runtime(&request).await.is_err());
        assert!(!fixture.provider.backend.lose_suspend.load(Ordering::SeqCst));
        fixture
            .adapter(&original_image)
            .verify_suspended_runtime(&request)
            .await
            .unwrap();
        assert_eq!(fixture.stored(&active.id).await, recovering);

        let newer_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let reserved = reserve_fenced_recovery(&fixture, &recovering).await;
        let database = fixture
            .mongo
            .client
            .database(&fixture.mongo.rows.namespace().db);
        let _claim = stage_recovery_fixture_claim(&database, &fixture.store, &reserved, true).await;
        let resumed = fenced_drive(&fixture, &active.id, SandboxStatus::Active, &newer_image).await;
        let before = active.runtime.as_ref().unwrap();
        let after = resumed.runtime.as_ref().unwrap();
        assert_eq!(after.runtime_id, before.runtime_id);
        assert_eq!(after.runtime_version, before.runtime_version);
        assert!(after.provision_generation > before.provision_generation);
        assert_ne!(after.boot_id, before.boot_id);
        assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
        assert_eq!(
            resumed.lifecycle.interruption,
            recovering.lifecycle.interruption
        );
        assert!(resumed.lifecycle.suspended_runtime.is_none());
        let snapshot = fixture.provider.backend.snapshot().await;
        assert_eq!(snapshot.workspaces, original.workspaces);
        assert_eq!(snapshot.worktrees, original.worktrees);
        assert_eq!(snapshot.homes, original.homes);
        let restored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(
            restored.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(restored.status, AgentStatus::Ready);
        let calls = fixture.provider.backend.calls.snapshot();
        for operation in ["create", "suspend", "resume"] {
            assert_eq!(
                calls
                    .iter()
                    .filter(|call| call.as_str() == operation)
                    .count(),
                1,
                "{calls:?}"
            );
        }
        assert!(calls.contains(&"resume-replay".into()));
        assert!(!calls.contains(&"delete-retained".into()));
        // NativeBackend::reclaim panics: recovery may not delete the original CRD.
        fixture.finish().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn older_recovery_without_retained_binding_fails_without_reclaiming_original_home() {
        use layer2_core::sandbox::store::{SandboxStore, SandboxWorkerStore};
        use layer2_core::sandbox::SandboxUnpublishedRecoveryVerifier;
        use mongodb::bson::{doc, Document};

        let image = runtime_image();
        let (fixture, active) = fenced_active(&image).await;
        let original_home = active.lifecycle.home.clone().unwrap();
        let calls = fixture.provider.backend.calls.snapshot();
        let recovering = fenced_loss(
            &fixture,
            &active,
            false,
            after_durable_boundary(&active).await,
        )
        .await;
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert!(recovering.runtime.is_none());
        assert!(recovering.retained_runtime_binding().is_none());
        assert_eq!(recovering.lifecycle.home.as_ref(), Some(&original_home));
        assert_eq!(
            fixture
                .store
                .runtime_loss_image(&recovering)
                .await
                .unwrap()
                .as_deref(),
            Some(image.as_str()),
        );
        let lease = recovering.in_flight_operation().unwrap();
        let rows = &fixture.mongo.rows;
        let outdated = rows
            .update_one(
                doc! {
                    "_id": recovering.id.as_str(),
                    "revision": i64::try_from(recovering.revision).unwrap(),
                    "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                    "runtime_loss_image.operation_id": &lease.op_id,
                },
                doc! {"$unset": {"runtime_loss_image": ""}},
            )
            .await
            .unwrap();
        assert_eq!(outdated.modified_count, 1);
        assert_eq!(
            fixture.store.runtime_loss_image(&recovering).await.unwrap(),
            None
        );
        assert!(matches!(
            fixture
                .store
                .unpublished_runtime_recovery_snapshot(&recovering.id)
                .await,
            Err(SandboxStoreError::Conflict),
        ));
        let stored = fixture.stored(&recovering.id).await;
        assert_eq!(stored, recovering);
        assert!(!stored.lifecycle.home.as_ref().unwrap().released);
        assert_eq!(fixture.provider.backend.calls.snapshot(), calls);
        assert_eq!(calls.iter().filter(|call| *call == "create").count(), 1);
        fixture.finish().await;

        // The numbered image verifier must also reject a historical row that
        // retained an image name but cannot prove an immutable original image.
        let (fixture, snapshot, _, _) = nonexecuting_recovery_tests::fenced_stalled(None).await;
        let mut historical = snapshot.sandbox;
        let home = historical.lifecycle.home.clone().unwrap();
        historical
            .lifecycle
            .suspended_runtime
            .as_mut()
            .unwrap()
            .runtime_version = "registry.example/runtime:historical".into();
        let rows: &mongodb::Collection<Document> = &fixture.mongo.rows;
        let result = rows
            .update_one(
                doc! {
                    "_id": historical.id.as_str(),
                    "revision": i64::try_from(historical.revision).unwrap(),
                },
                doc! {"$set": {"record": mongodb::bson::serialize_to_bson(&historical).unwrap()}},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        let reread = fixture
            .store
            .unpublished_runtime_recovery_snapshot(&historical.id)
            .await
            .unwrap();
        assert_eq!(reread.sandbox, historical);
        let calls = fixture.provider.backend.calls.snapshot();
        let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
            fixture.adapter(&image),
            "test".into(),
        );
        assert!(matches!(
            verifier.verify(&reread).await,
            Err(SandboxStoreError::InvalidTransaction(
                "the original runtime image could not be verified"
            )),
        ));
        let preserved = fixture.stored(&historical.id).await;
        assert_eq!(preserved, historical);
        assert_eq!(preserved.lifecycle.home.as_ref(), Some(&home));
        assert!(!preserved.lifecycle.home.unwrap().released);
        assert_eq!(fixture.provider.backend.calls.snapshot(), calls);
        assert_eq!(calls.iter().filter(|call| *call == "create").count(), 1);
        fixture.finish().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
        use mongodb::bson::{doc, Document};

        let image = runtime_image();
        let (fixture, active) = fenced_active(&image).await;
        fixture.provider.backend.restart_process().await;
        let observed_at = rfc3339_at(after_durable_boundary(&active).await);
        let store = &fixture.store;
        let database = fixture
            .mongo
            .client
            .database(&fixture.mongo.rows.namespace().db);
        let loss = SandboxRuntimeLossRequest {
            sandbox_id: active.id.clone(),
            expected_revision: active.revision,
            expected_runtime: active.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at,
        };
        assert_eq!(
            store.recover_runtime_loss(loss.clone()).await.unwrap(),
            SandboxRuntimeLossOutcome::RecoveryScheduled
        );
        let recovering = fixture.stored(&active.id).await;
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert_eq!(
            recovering.lifecycle.suspended_runtime.as_deref(),
            active.runtime.as_ref()
        );
        assert_eq!(recovering.lifecycle.home, active.lifecycle.home);

        let phases = store.sandbox_phases("reviving");
        let rows = database.collection::<Document>("sandboxes");
        let identity = doc! {"_id": active.id.as_str()};
        let reserved = reserve_fenced_recovery(&fixture, &recovering).await;
        let stale = stage_recovery_fixture_claim(&database, store, &reserved, true).await;
        let Confirmed::Applied(successor) = phases
            .claim_expired_operation(&stale, "fixture-recovery-successor", stale.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("the successor must claim the expired recovery");
        };
        assert_eq!(successor.lease.op_id, stale.lease.op_id);
        assert_eq!(successor.lease.op_fence, stale.lease.op_fence + 1);
        let current = rows.find_one(identity.clone()).await.unwrap().unwrap();

        assert_eq!(
            store.recover_runtime_loss(loss).await.unwrap(),
            SandboxRuntimeLossOutcome::Superseded
        );
        let request = fixture.provider.backend.request().await;
        let calls = fixture.provider.backend.calls.snapshot();
        let worker = retained_worker(store.clone(), fixture.adapter(&image)).await;
        assert_eq!(
            phases
                .renew_operation_lease(&stale, phases.server_time_ms().await.unwrap())
                .await
                .unwrap(),
            Confirmed::StaleFence,
        );
        assert!(worker
            .prove_stopped_without_revive_launch(&store, &stale)
            .await
            .unwrap()
            .is_none());
        assert_eq!(fixture.provider.backend.calls.snapshot(), calls);
        assert_eq!(fixture.provider.backend.request().await, request);
        assert_eq!(rows.find_one(identity).await.unwrap(), Some(current));
        fixture.finish().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn missing_original_home_or_provider_object_never_creates_an_empty_replacement() {
        use layer2_core::sandbox::store::SandboxStore;

        for lose_home in [false, true] {
            use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
            use crate::store::MongoSandboxStore;

            let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
            let store = Arc::new(store);
            let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
            let native = fixture::NativeFixture::new(&mut active).await;
            store.create_sandbox(active.clone()).await.unwrap();
            assert_eq!(
                store
                    .recover_runtime_loss(SandboxRuntimeLossRequest {
                        sandbox_id: active.id.clone(),
                        expected_revision: active.revision,
                        expected_runtime: active.runtime.clone(),
                        native_retirement_finality: false,
                        retain_runtime: true,
                        interruption_cause: Default::default(),
                        observed_at: layer2_core::now_rfc3339(),
                    })
                    .await
                    .unwrap(),
                SandboxRuntimeLossOutcome::RecoveryScheduled,
            );
            let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
            assert_eq!(recovering.status, SandboxStatus::Reviving);
            assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
            assert_eq!(
                recovering.lifecycle.suspended_runtime.as_deref(),
                active.runtime.as_ref()
            );
            let source = active
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap();
            let calls_before_loss = {
                let mut state = native.api.state.lock().unwrap();
                let missing = if lose_home { api::VOLUME } else { api::MEMBER };
                assert!(state.rows.remove(missing).is_some());
                assert!(state
                    .rows
                    .contains_key(if lose_home { api::MEMBER } else { api::VOLUME }));
                state.calls.len()
            };
            let storage = native.adapter.home_volumes().unwrap();
            if lose_home {
                assert!(storage.verify(&source).await.is_err());
            }
            let mut reserved = recovering.clone();
            let lease = reserved.in_flight_operation().unwrap().clone();
            reserved
                .verify_revive_home(reserved.retained_home_recovery().unwrap(), &lease)
                .unwrap();
            assert_eq!(
                reserved
                    .reserve_lifecycle_runtime_generation(
                        2,
                        &lease.owner_member,
                        lease.op_fence,
                        layer2_core::now_rfc3339()
                    )
                    .unwrap(),
                2
            );
            store
                .save_sandbox(recovering.revision, reserved.clone())
                .await
                .unwrap();
            let ctx = stage_recovery_fixture_claim(&database, &store, &reserved, false).await;
            let worker = retained_worker(store.clone(), native.adapter.clone()).await;
            assert!(worker
                .prove_stopped_without_revive_launch(&store, &ctx)
                .await
                .unwrap()
                .is_none());
            let stopped = store.get_sandbox(&recovering.id).await.unwrap().unwrap();
            assert_ne!(stopped.status, SandboxStatus::Active);
            assert_eq!(stopped.lifecycle.home, active.lifecycle.home);
            assert_eq!(
                stopped.lifecycle.suspended_runtime.as_deref(),
                active.runtime.as_ref()
            );
            {
                let state = native.api.state.lock().unwrap();
                assert!(state.calls[calls_before_loss..]
                    .iter()
                    .all(|(method, _)| method == "GET"));
            }
            database.drop().await.unwrap();
        }
    }
}
