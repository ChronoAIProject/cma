use super::super::retirement_retry_tests::{confirmed_home, mongo};
use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::{doc, Document};

#[path = "finality.rs"]
mod finality;
#[path = "finality_worker_stack_tests.rs"]
mod finality_worker_stack;
#[path = "preemption.rs"]
mod preemption;
#[path = "route.rs"]
mod route;

const NOW: i64 = 1_800_000_000_000;
const MEMBER: &str = "test-manager";

async fn seed_prepared_mint(database: &mongodb::Database, parent: &Sandbox, op_id: &str) {
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": parent.id.as_str(), "document_schema_version": 1_i64, "record": {
                "operation_id": op_id, "sandbox_id": parent.id.as_str(),
                "owner": parent.owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": "a".repeat(64),
                              "request_digest": "b".repeat(64) },
                "original_holder": MEMBER, "original_fence": 1_i64,
                "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                "state": "accepted",
            },
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_reads_current_policy_when_it_sets_the_purge_deadline() {
    exercise_retirement_policy(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_remains_discoverable_at_deadline_and_publishes_once() {
    exercise_retirement_policy(true).await;
}

async fn exercise_retirement_policy(at_deadline: bool) {
    use crate::agent_manager::shard_router::DispatchRouting;

    let (database, store) = mongo().await;
    let member = "live-policy-worker";
    let store = Arc::new(store.enable_agent_ownership(member.into()).await.unwrap());
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
    store.create_sandbox(created.clone()).await.unwrap();
    let sealed = store
        .retire_owner_sandbox(&created, &layer2_core::rfc3339_at(now), |id, outcome| {
            assert_eq!(id, &created.id);
            assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&created.id).await.unwrap().unwrap(),
        sealed
    );
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert!(sealed.purge_after.is_none());
    let publication_time = if at_deadline {
        let deadline_ms = sealed.operation_lease().unwrap().deadline_at_ms;
        SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(deadline_ms).unwrap())
    } else {
        now
    };

    let source = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
    let worker = harness.worker_with_policy_source(
        member,
        harness.credentials.clone(),
        Duration::from_secs(60),
        source.clone(),
    );
    worker.install_sealed_retirements(store.clone()).unwrap();
    source
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retention_grace = Duration::from_secs(120);
    // The attempt's numbered deadline must leave the sealed retirement discoverable.
    let routing = DispatchRouting::fixture();
    assert_eq!(
        worker.run_due_in(publication_time, &routing).await.unwrap(),
        1
    );
    let retired = store.get_sandbox(&created.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(
        retired.purge_after,
        Some(rfc3339_at(publication_time + Duration::from_secs(120)))
    );
    assert_eq!(
        worker
            .run_due_in(publication_time + Duration::from_millis(1), &routing)
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.get_sandbox(&created.id).await.unwrap(), Some(retired));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_across_restart_preserves_history_without_snapshot_cleanup() {
    let (database, store) = mongo().await;
    crate::sandbox::worker_tests::retirement_checkpoint_tests::retirement_across_restart_preserves_history_without_snapshot_cleanup(database, store).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_wake_requires_an_exact_seal_after_an_unknown_commit() {
    Box::pin(super::super::retirement_retry_tests::exercise_retirement_commit_uncertainty()).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_replays_reserved_mints() {
    crate::sandbox::worker_tests::base_retirement::exercise_retirement_mint_reservation().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unreachable_runtime_seals_every_child_command_trigger_and_three_debts() {
    Box::pin(route::exercise_owned_route_retirement(false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn b5_all_three_debts_commit_with_fence_and_owner_slot_release() {
    Box::pin(route::exercise_owned_route_retirement(true)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_refuses_quarantined_and_inconsistent_parent_rows() {
    use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;

    let (database, store) = mongo().await;
    let mut parent = Fixture::new().await.harness.create().await;
    parent.lifecycle.home = Some(confirmed_home(&parent.id, "fixture-validation-home"));
    parent.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let parents = database.collection::<Document>("sandboxes");
    let filter = doc! { "_id": parent.id.as_str() };
    let quarantine = "retained_sandbox_quarantine";
    let fault = doc! { "reason": "invalid_retained_sandbox", "detected_at": &parent.created_at };
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-validated-retirement",
        member: MEMBER,
        now_ms,
    };
    let source = retirement_snapshot(&database, &parent).await;
    for damage in [
        doc! { (quarantine): &fault },
        doc! { "work_ready_at": "1970-01-01T00:00:00Z" },
    ] {
        parents
            .update_one(filter.clone(), doc! { "$set": damage })
            .await
            .unwrap();
        let rejected = retirement_snapshot(&database, &parent).await;
        assert!(matches!(
            store
                .seal_retirement_with_wake(&request, |_, _| panic!("invalid parent woke outbox"))
                .await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        assert_eq!(retirement_snapshot(&database, &parent).await, rejected);
        parents
            .replace_one(filter.clone(), source.parent.clone())
            .await
            .unwrap();
    }
    let mut wakes = 0;
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |_, _| wakes += 1)
        .await
        .unwrap()
    else {
        panic!("the repaired aggregate must seal");
    };
    assert_eq!(wakes, 1);
    let settled_at = mongodb::bson::DateTime::now().timestamp_millis();
    settle_single_retirement_home(&store, &parent.id, settled_at).await;
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    let settled = retirement_snapshot(&database, &parent).await;
    for damage in [
        doc! { (quarantine): &fault },
        doc! { "runtime_version": "fixture-inconsistent-projection" },
    ] {
        parents
            .update_one(filter.clone(), doc! { "$set": damage })
            .await
            .unwrap();
        let rejected = retirement_snapshot(&database, &parent).await;
        assert!(matches!(
            store
                .publish_retirement(&target, settled_at, retention)
                .await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        assert_eq!(retirement_snapshot(&database, &parent).await, rejected);
        parents
            .replace_one(filter.clone(), settled.parent.clone())
            .await
            .unwrap();
    }
    assert!(matches!(
        store
            .publish_retirement(&target, settled_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    assert!(store.check_retirement_removal(&target, None).await.unwrap());
    parents
        .update_one(filter, doc! { "$set": { (quarantine): fault } })
        .await
        .unwrap();
    assert!(matches!(
        store.check_retirement_removal(&target, None).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_rolls_back_payable_debt_slot_release_and_fence_on_seal_error() {
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;

    let (database, store) = mongo().await;
    let mut parent = Fixture::new().await.harness.create().await;
    let (home, binding) = crate::store::MongoSandboxStore::native_retained_home_and_runtime_fixture(
        parent.id.as_str(),
    );
    let at_ms = i64::try_from(seconds_from_rfc3339(&parent.created_at).unwrap()).unwrap() * 1_000;
    seed_retained_retirement_predecessor_with_native_pair(
        &mut parent,
        SandboxStatus::Pausing,
        MEMBER,
        at_ms,
        home,
        binding,
    );
    parent.lifecycle.paused_notice = Some("fixture pause notice".into());
    parent.revision = 1;
    assert!(parent.lifecycle.home_recovery.is_some());
    let predecessor = parent.in_flight_operation().unwrap().clone();
    store.create_sandbox(parent.clone()).await.unwrap();
    database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! { "_id": parent.id.as_str() },
            doc! { "$set": { "op_lease": mongodb::bson::serialize_to_document(&predecessor).unwrap() } },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    seed_prepared_mint(
        &database,
        &parent,
        "mint_00000000-0000-4000-8000-000000000021",
    )
    .await;

    let before = retirement_snapshot(&database, &parent).await;
    assert!(before.debts.is_empty());
    let capacity = store.owner_capacity(&parent.owner).await.unwrap();
    assert_eq!(capacity.counts, [(parent.status, 1)]);
    assert_eq!(capacity.retiring_released, 0);
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "test-retire-rollback",
        member: MEMBER,
        now_ms: NOW,
    };
    assert_seal_rollback(&database, &store, &parent, &request).await;
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected a fresh retirement seal");
    };
    assert_eq!(receipt.op_fence, predecessor.op_fence + 1);
    let committed = retirement_snapshot(&database, &parent).await;
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    let aggregate = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert!(aggregate.lifecycle.paused_notice.is_none());
    assert!(aggregate.lifecycle.home_recovery.is_none());
    assert_eq!(aggregate.lifecycle.home, parent.lifecycle.home);
    let capacity = store.owner_capacity(&parent.owner).await.unwrap();
    assert!(capacity.counts.is_empty());
    assert_eq!(capacity.retiring_released, 1);
    let original_release = committed
        .parent
        .get_document("owner_slot_release_origin")
        .unwrap();
    let fence = i64::try_from(receipt.op_fence).unwrap();
    assert_eq!(original_release.get_str("op_id").unwrap(), receipt.op_id);
    assert_eq!(original_release.get_i64("op_fence").unwrap(), fence);
    assert_eq!(
        committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
        1
    );
    assert_eq!(committed.debts.len(), 2);
    let keys = DeterministicKeyTree::new(parent.id.as_str(), &receipt.op_id, receipt.op_fence);
    for kind in [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::HomeStorageRelease,
    ] {
        let debt = committed
            .debts
            .iter()
            .find(|debt| debt.get_str("kind").unwrap() == kind.as_str())
            .unwrap();
        assert_eq!(debt.get_str("op_id").unwrap(), receipt.op_id);
        assert_eq!(debt.get_i64("op_fence").unwrap(), fence);
        assert_eq!(debt.get_str("status").unwrap(), "pending");
        assert_eq!(
            debt.get_str("debt_key").unwrap(),
            keys.compensation_debt_key(kind).as_str()
        );
    }
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(retirement_snapshot(&database, &parent).await, committed);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retire_preempts_each_nonterminal_state_and_replay_keeps_three_keys() {
    preemption::exercise_retirement_preemption(false).await;
    preemption::exercise_retirement_preemption(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_and_erasure_require_settled_debts_and_physical_finality() {
    Box::pin(finality::exercise_removal_finality()).await;
}
