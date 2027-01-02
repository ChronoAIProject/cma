use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStore;
use mongodb::bson::{doc, Document};

#[path = "k1_mongo/process_loss.rs"]
mod process_loss;
#[path = "k1_mongo/recovery_audit.rs"]
mod recovery_audit;
#[path = "k1_mongo/routed_restart.rs"]
mod routed_restart;

async fn active_native() -> (FencedNativeFixture, Sandbox) {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    (fixture, active)
}

async fn observe_loss(fixture: &FencedNativeFixture, active: &Sandbox) -> Sandbox {
    admit_observed_loss(&fixture.store, active).await;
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

// These worker cases start from committed provider loss, including a Pod already gone.
// The routed restart cases exercise discovery and publication before entering Op 7.
async fn admit_observed_loss(store: &MongoSandboxStore, sandbox: &Sandbox) {
    let row = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let at = after_durable_boundary(&row).await;
    let outcome = store
        .recover_runtime_loss(SandboxRuntimeLossRequest {
            sandbox_id: row.id.clone(),
            expected_revision: row.revision,
            expected_lease: row.operation_lease().cloned(),
            expected_runtime: row.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: rfc3339_at(at),
        })
        .await
        .unwrap();
    assert_eq!(outcome, SandboxRuntimeLossOutcome::RecoveryScheduled);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_process_loss_after_settled_revive_reopens_the_original_agent() {
    let (mut fixture, active) = active_native().await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let active = fixture.stored(&active.id).await;
    let paused = fixture.pause(&active).await;
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id,
            paused.owner,
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let before = fixture
        .drive(&active.id, SandboxStatus::Active, &runtime_image())
        .await;
    let prior = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(prior.status, AgentStatus::Ready);
    assert!(prior.operation_lease().is_none());
    assert!(prior.operation_fence() > 0);

    fixture.backend().lose_process().await;
    let recovering = observe_loss(&fixture, &before).await;
    let parked = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    let lease = parked
        .operation_lease()
        .expect("a settled child needs authority for this Revive");
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(lease.op_id, recovering.in_flight_operation().unwrap().op_id);
    assert_eq!(lease.op_fence, prior.operation_fence() + 1);

    let due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(
            u64::try_from(recovering.in_flight_operation().unwrap().lease_until_ms).unwrap(),
        );
    fixture
        .step(
            &before.id,
            due + Duration::from_millis(10),
            &runtime_image(),
        )
        .await;
    let after = fixture
        .drive(&before.id, SandboxStatus::Active, &runtime_image())
        .await;
    let restored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_ne!(
        after.runtime.as_ref().unwrap().boot_id,
        before.runtime.as_ref().unwrap().boot_id
    );
    assert_eq!(after.lifecycle.home, before.lifecycle.home);
    assert_eq!(restored.status, AgentStatus::Ready);
    assert_eq!(
        restored.conversation.conversation_id,
        prior.conversation.conversation_id
    );
    assert_eq!(restored.operation_fence(), lease.op_fence);
    assert!(restored.operation_lease().is_none());
    fixture.finish().await;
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
async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
    let (fixture, active) = active_native().await;
    fixture.backend().restart_process().await;
    let observed_at = rfc3339_at(after_durable_boundary(&active).await);
    let stale_observation = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_lease: active.operation_lease().cloned(),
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
        .prove_stopped_without_revive_launch(store, &stale, &|| true)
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
async fn process_loss_retains_object_home_and_conversations_across_every_worker_restart() {
    process_loss::retains_object_home_and_conversations_across_every_worker_restart().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn routed_binding_page_recovers_in_place_process_restart() {
    routed_restart::recover_in_place_process_restart(routed_restart::RestartCase::Live).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a failpoint-enabled replica set"]
async fn routed_loss_retries_two_delayed_aborts_and_interrupts_once() {
    routed_restart::recover_in_place_process_restart(routed_restart::RestartCase::DelayedAborts)
        .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a failpoint-enabled replica set"]
async fn routed_loss_settles_a_delayed_commit_and_interrupts_once() {
    routed_restart::recover_in_place_process_restart(routed_restart::RestartCase::DelayedCommit)
        .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a failpoint-enabled replica set"]
async fn routed_loss_proves_the_committed_recovery_of_a_starting_sibling() {
    routed_restart::recover_in_place_process_restart(routed_restart::RestartCase::UnknownCommit)
        .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_unlaunched_loss_recovers_in_place_process_restart() {
    routed_restart::recover_in_place_process_restart(routed_restart::RestartCase::Expired).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_loss_readmits_a_fence_only_parked_agent_and_reopens_its_conversation() {
    routed_restart::recover_in_place_process_restart(
        routed_restart::RestartCase::ExpiredWithSettledChild,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_original_home_or_provider_object_never_creates_an_empty_replacement() {
    use super::super::reopen_retirement_tests::k1_mongo::reopen_worker;
    use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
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
        admit_observed_loss(&store, &active).await;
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
