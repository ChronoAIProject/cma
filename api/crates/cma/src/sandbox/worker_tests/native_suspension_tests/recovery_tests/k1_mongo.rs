use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStore;
use mongodb::bson::{doc, Document};

use super::super::reopen_retirement_tests::k1_mongo::reopen_worker;

#[path = "k1_mongo/recovery_audit.rs"]
mod recovery_audit;

async fn active_native() -> (FencedNativeFixture, Sandbox) {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    (fixture, active)
}

async fn observe_loss(fixture: &FencedNativeFixture, active: &Sandbox) -> Sandbox {
    let now = after_durable_boundary(active).await;
    SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&runtime_image()),
        Arc::new(fixture.policy()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
    let recovering = fixture.stored(&active.id).await;
    assert_eq!(recovering.status, SandboxStatus::Reviving);
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        recovering.retained_runtime_binding(),
        active.runtime.as_ref()
    );
    assert!(recovering.runtime.is_none());
    recovering
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn older_recovery_without_retained_binding_fails_without_reclaiming_original_home() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::store::SandboxWorkerStore;

    let (fixture, active) = active_native().await;
    fixture.backend().lose_process().await;
    let recovering = observe_loss(&fixture, &active).await;
    let admitted = fixture.context(&active.id).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let remaining_ms = admitted.lease.lease_until_ms - phases.server_time_ms().await.unwrap();
    if let Ok(remaining_ms) = u64::try_from(remaining_ms) {
        tokio::time::sleep(Duration::from_millis(remaining_ms + 10)).await;
    }
    let Confirmed::Applied(context) = phases
        .claim_expired_operation(&admitted, "fixture-member", admitted.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the recovery must be claimed by the numbered worker");
    };
    assert_eq!(context.lease.op_id, admitted.lease.op_id);
    assert_eq!(context.lease.op_fence, admitted.lease.op_fence + 1);

    let rows = fixture.database().collection::<Document>("sandboxes");
    let identity = doc! { "_id": active.id.as_str() };
    // Import the historical form without inventing a new operation or changing
    // custody. The loss-issued Revive and its durable history are retained.
    let result = rows
        .update_one(
            doc! {
                "_id": active.id.as_str(),
                "op_lease.op_id": &context.lease.op_id,
                "op_lease.op_fence": i64::try_from(context.lease.op_fence).unwrap(),
            },
            doc! { "$unset": {
                "record.lifecycle.suspended_runtime": "",
                "runtime_image": "",
                "runtime_loss_image": "",
            } },
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let mut historical = recovering;
    historical.hydrate_operation_lease(Some(context.lease.clone()));
    historical.lifecycle.suspended_runtime = None;
    assert_eq!(fixture.stored(&active.id).await, historical);
    assert!(fixture
        .store
        .runtime_loss_image(&historical)
        .await
        .unwrap()
        .is_none());
    let row = rows.find_one(identity.clone()).await.unwrap().unwrap();
    let calls = fixture.backend().calls.snapshot();
    let original_request = fixture.backend().request().await;
    let worker = fixture.worker(&runtime_image());
    assert_eq!(
        worker.run_one(&active.id, SystemTime::now()).await,
        Err(SandboxStoreError::RetainedRuntimeUnverified),
    );
    let refusal = worker
        .execute_retained_revive(
            &fixture.store,
            &context,
            None,
            &fixture.credential_custody(),
        )
        .await;
    assert!(matches!(
        refusal,
        Err(PhaseBError::RetainedRuntimeUnverified)
    ));
    assert_eq!(rows.find_one(identity).await.unwrap(), Some(row));
    let held = fixture.stored(&active.id).await;
    assert_eq!(held, historical);
    assert_eq!(held.lifecycle.home, active.lifecycle.home);
    assert!(!held.lifecycle.home.unwrap().released);
    assert_eq!(fixture.backend().request().await, original_request);
    assert_eq!(fixture.backend().calls.snapshot(), calls);
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.as_str() == "create")
            .count(),
        1
    );
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn process_loss_retains_object_home_and_conversations_across_every_worker_restart() {
    use layer2_core::sandbox::store::{SandboxEventStore, WorktreeStore};

    let (mut fixture, active) = active_native().await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let workspace = fixture
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = fixture
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original = fixture.backend().snapshot().await;
    let before_events = fixture
        .store
        .sandbox_events(&active.id, 0, 200)
        .await
        .unwrap();
    let before_observation = SystemTime::now();
    fixture.backend().lose_process_and_report_suspended().await;
    let recovering = observe_loss(&fixture, &active).await;
    let completed_observation = SystemTime::now();
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(
        interruption.cause,
        layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
    );
    assert!(
        (rfc3339_at(before_observation)..=rfc3339_at(completed_observation))
            .contains(&interruption.detected_at)
    );
    assert_eq!(
        interruption.memory_limit_mib,
        active.profile.content.memory_mib
    );
    let expected_interruption = layer2_core::sandbox::SandboxInterruption {
        cause: layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: interruption.detected_at.clone(),
        memory_limit_mib: active.profile.content.memory_mib,
    };
    assert_eq!(interruption, &expected_interruption);
    let original_claim = fixture.context(&active.id).await;
    assert_eq!(original_claim.lease.op_kind, MajorOpKind::ReviveSandbox);
    let mut business_record = recovering.clone();
    business_record.hydrate_operation_lease(None);
    assert_eq!(
        serde_json::from_slice::<Sandbox>(&serde_json::to_vec(&recovering).unwrap()).unwrap(),
        business_record,
    );
    let database = fixture.database();
    let persisted = database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let persisted_lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(
            persisted.get_document("op_lease").unwrap().clone(),
        )
        .unwrap();
    assert_eq!(persisted_lease, original_claim.lease);
    assert_eq!(recovering.operation_lease(), Some(&persisted_lease));
    let replica = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    assert_eq!(
        replica.get_sandbox(&active.id).await.unwrap(),
        Some(recovering.clone())
    );
    let loss_events = recovery_audit::assert_loss(
        &replica,
        &active.id,
        &persisted,
        &expected_interruption,
        &before_events,
    )
    .await;
    assert_eq!(
        fixture
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );

    // The provider lost compute but retained the same allocation and Home.
    // The next worker must reconfirm the stopped source under the loss-issued
    // operation before it can apply and replay Resume.
    fixture.backend().lose_resume.store(true, Ordering::SeqCst);
    let due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(original_claim.lease.lease_until_ms).unwrap());
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(10)).await;
    }
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    fixture.step(&active.id, SystemTime::now(), &newer).await;
    assert!(!fixture.backend().lose_resume.load(Ordering::SeqCst));
    let awaiting_reply = fixture.stored(&active.id).await;
    assert_eq!(awaiting_reply.status, SandboxStatus::Reviving);
    assert_eq!(awaiting_reply.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        awaiting_reply.lifecycle.interruption,
        Some(expected_interruption.clone())
    );
    assert_eq!(
        awaiting_reply.in_flight_operation().unwrap().op_id,
        original_claim.lease.op_id
    );
    let resumed = fixture
        .drive(&active.id, SandboxStatus::Active, &newer)
        .await;
    let before = active.runtime.as_ref().unwrap();
    let after = resumed.runtime.as_ref().unwrap();
    assert_eq!(after.runtime_id, before.runtime_id);
    assert_eq!(after.runtime_version, before.runtime_version);
    assert!(after.provision_generation > before.provision_generation);
    assert_ne!(after.boot_id, before.boot_id);
    assert_eq!(
        resumed.operation_lease().unwrap().op_id,
        original_claim.lease.op_id
    );
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert!(resumed.lifecycle.interruption.is_none());
    assert!(resumed.lifecycle.suspended_runtime.is_none());
    recovery_audit::assert_completion(
        &database,
        &replica,
        &resumed,
        &original_claim.lease,
        &loss_events,
        &agent.id,
    )
    .await;
    let restored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(restored.status, AgentStatus::Ready);
    assert_eq!(
        restored.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        fixture.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert_eq!(
        fixture.store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    let snapshot = fixture.backend().snapshot().await;
    assert_eq!(snapshot.workspaces, original.workspaces);
    assert_eq!(snapshot.worktrees, original.worktrees);
    assert_eq!(snapshot.homes, original.homes);
    let calls = fixture.backend().calls.snapshot();
    for operation in ["create", "resume"] {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.as_str() == operation)
                .count(),
            1,
            "{calls:?}"
        );
    }
    assert!(calls
        .iter()
        .any(|call| call == "verify-suspended" || call == "inspect-retained-predecessor"));
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
    let (fixture, active) = active_native().await;
    fixture.backend().restart_process().await;
    let observed_at = rfc3339_at(after_durable_boundary(&active).await);
    let stale_observation = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at,
    };
    let recovering = observe_loss(&fixture, &active).await;
    let store = &fixture.store;
    let phases = store.sandbox_phases("reviving");
    let rows = fixture.database().collection::<Document>("sandboxes");
    let identity = doc! { "_id": active.id.as_str() };
    let original = recovering.in_flight_operation().unwrap();
    let expiry = phases.server_time_ms().await.unwrap() - 1;
    let expired = rows
        .update_one(
            doc! {
                "_id": active.id.as_str(),
                "op_lease.op_id": &original.op_id,
                "op_lease.op_fence": i64::try_from(original.op_fence).unwrap(),
            },
            doc! { "$set": { "op_lease.lease_until_ms": expiry } },
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    let stale = fixture.context(&active.id).await;
    assert_eq!(stale.lease.op_id, original.op_id);
    assert_eq!(stale.lease.op_fence, original.op_fence);
    assert_eq!(stale.lease.lease_until_ms, expiry);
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
    let request = fixture.backend().request().await;
    let calls = fixture.backend().calls.snapshot();
    assert_eq!(
        store.recover_runtime_loss(stale_observation).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        phases
            .renew_operation_lease(&stale, phases.server_time_ms().await.unwrap())
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    let worker = fixture.worker_for(&runtime_image(), &stale.lease.owner_member);
    assert!(worker
        .prove_stopped_without_revive_launch(store, &stale)
        .await
        .unwrap()
        .is_none());
    assert_eq!(rows.find_one(identity).await.unwrap(), Some(current));
    assert_eq!(fixture.backend().request().await, request);
    assert_eq!(fixture.backend().calls.snapshot(), calls);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_original_home_or_provider_object_never_creates_an_empty_replacement() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::agent_manager::takeover::SandboxOperationAuthority;
    use crate::sandbox::worker::{fenced_timeout::OperationContext, SandboxReceiverCustody};
    use layer2_core::agent_ownership::WorkScope;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct MissingReceiver(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for MissingReceiver {
        async fn confirm_operation(
            &self,
            _: &WorkScope<'_>,
            _: &OperationContext,
        ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    for missing in [api::VOLUME, api::MEMBER] {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store);
        let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
        let native = fixture::NativeFixture::new(&mut active).await;
        store.create_sandbox(active.clone()).await.unwrap();
        {
            let mut state = native.api.state.lock().unwrap();
            assert!(state.rows.remove(api::POD).is_some());
            state.rows.get_mut(api::MEMBER).unwrap()["spec"]["operatingMode"] =
                serde_json::json!("Suspended");
        }
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        SandboxReconciler::new(
            store.clone(),
            native.adapter.clone(),
            Arc::new(harness.policy),
            "test".into(),
        )
        .initialize(after_durable_boundary(&active).await)
        .await
        .unwrap();
        let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert!(recovering.runtime.is_none());
        assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
        assert_eq!(
            recovering.retained_runtime_binding(),
            active.runtime.as_ref()
        );
        let original = recovering.in_flight_operation().unwrap();
        let first_call = {
            let mut state = native.api.state.lock().unwrap();
            assert!(state.rows.remove(missing).is_some());
            let remaining = if missing == api::VOLUME {
                api::MEMBER
            } else {
                api::VOLUME
            };
            assert!(state.rows.contains_key(remaining));
            state.calls.len()
        };

        let phases = store.sandbox_phases("reviving");
        let rows = database.collection::<Document>("sandboxes");
        let expired = rows
            .update_one(
                doc! { "_id": active.id.as_str(), "op_lease.op_id": &original.op_id },
                doc! { "$set": { "op_lease.lease_until_ms": phases.server_time_ms().await.unwrap() - 1 } },
            )
            .await
            .unwrap();
        assert_eq!(expired.modified_count, 1);
        let (worker, effects) =
            reopen_worker(&database, &store, "fixture-member", native.adapter.clone()).await;
        let refused = MissingReceiver::default();
        let attempts = refused.0.clone();
        let before_dispatch = native.api.state.lock().unwrap().calls.len();
        worker
            .install_scoped_operations(store.clone(), refused, effects)
            .unwrap();
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
                .await
                .unwrap(),
            0,
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        {
            let state = native.api.state.lock().unwrap();
            let proof_reads = &state.calls[before_dispatch..];
            assert!(
                proof_reads.iter().any(|(method, resource)| method == "GET" && resource == missing),
                "the worker must inspect missing {missing} before it falls back to receiver custody: {proof_reads:?}",
            );
            assert!(proof_reads.iter().all(|(method, _)| method == "GET"));
        }
        let stopped = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(stopped.status, SandboxStatus::Reviving);
        assert_eq!(stopped.lifecycle.home, active.lifecycle.home);
        assert_eq!(stopped.retained_runtime_binding(), active.runtime.as_ref());
        assert_eq!(stopped.in_flight_operation().unwrap().op_id, original.op_id);
        assert!(!stopped.lifecycle.home.unwrap().released);
        {
            let state = native.api.state.lock().unwrap();
            assert!(state.calls.len() > first_call);
            assert!(state.calls[first_call..]
                .iter()
                .all(|(method, _)| method == "GET"));
        }
        database.drop().await.unwrap();
    }
}
