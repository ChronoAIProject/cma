use super::SealedFixture;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker_tests::base_credential_rotation::open_numbered_create_fixture;
use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::support::{
    open_manager, seed_accepted_mint,
};
use crate::sandbox::worker_tests::native_suspension_tests::Fixture;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
use crate::store::MongoRegistrationCapacityStore;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionResult, SandboxAdmissionStore,
    SandboxStore, SandboxStoreError,
};
use layer2_core::sandbox::{SandboxOrigin, SandboxStatus};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree, OutboxStatus};
use mongodb::bson::{doc, DateTime, Document};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reachable_receiver_advances_persisted_close_without_releasing_quota() {
    let fixture = SealedFixture::open("immediate_release").await;
    let before = fixture.snapshot().await;
    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    assert_eq!(
        committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
        before
            .quota
            .as_ref()
            .map_or(0, |row| row.get_i64("fence").unwrap())
            + 1,
    );
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    let child = &committed.hierarchy["agents"][0];
    assert_eq!(child.get_str("status").unwrap(), "deleted");
    assert_eq!(
        child.get_i64("revision").unwrap(),
        i64::try_from(fixture.child.revision + 1).unwrap()
    );
    assert!(!child.get_bool("work_pending").unwrap());
    let retained = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, SandboxStatus::Retiring);
    assert_eq!(retained.runtime, fixture.parent.runtime);
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        fixture
            .store
            .publish_retirement(
                &target,
                DateTime::now().timestamp_millis(),
                Duration::from_secs(60)
            )
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-peer"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_two_managers_at_disk_ceiling(
) {
    let (database, seed) = open_numbered_create_fixture().await;
    MongoRegistrationCapacityStore::open(database.client(), database.name(), true)
        .await
        .unwrap();
    let relay = "http://127.0.0.1:1";
    let (left, first) = open_manager(&database, "fixture-first-manager", relay.into()).await;
    let (right, second) = open_manager(&database, "fixture-second-manager", relay.into()).await;
    let left = left.as_ref().clone().with_global_sandbox_limit(1);
    let right = right.as_ref().clone().with_global_sandbox_limit(1);
    left.install_sandbox_admission_routing_fixture().unwrap();
    right.install_sandbox_admission_routing_fixture().unwrap();
    let member = seed
        .seed_native_retirement_fixture("sbx_b5b_at_capacity")
        .await;
    let parent = seed.get_sandbox(&member.sandbox_id).await.unwrap().unwrap();
    seed.seed_b5_owned_route(&database, &parent, "capacity", "e")
        .await;
    seed_accepted_mint(
        &database,
        &parent,
        "mint_00000000-0000-4000-8000-000000000032",
    )
    .await;
    let fixture = Fixture::new().await;
    let build_admission = async |name: &str| {
        let mut sandbox = fixture.harness.create().await;
        sandbox.owner.clone_from(&parent.owner);
        sandbox.name = name.into();
        sandbox.origin = SandboxOrigin::Lifecycle {
            operation_id: format!("fixture-create-{}", sandbox.id),
        };
        let at = sandbox.created_at.clone();
        SandboxAdmission::new(sandbox, SandboxAdmissionName::Allocate(name.into()), 1, at).unwrap()
    };
    let first_admission = build_admission("first replacement").await;
    let second_admission = build_admission("second replacement").await;
    let now_ms = DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-at-capacity",
        member: "fixture-first-manager",
        now_ms,
    };
    let (retired, a, b) = tokio::join!(
        left.seal_retirement(&request),
        left.admit_sandbox(first_admission.clone()),
        right.admit_sandbox(second_admission.clone())
    );
    let RetirementOutcome::Sealed(receipt) = retired.unwrap() else {
        panic!("the capped owner must be able to retire");
    };
    for result in [a, b] {
        assert!(
            matches!(
                result,
                Err(SandboxStoreError::GlobalCapacityReached
                    | SandboxStoreError::LimitReached { .. })
            ),
            "admission while the only home is held: {result:?}"
        );
    }
    let sealed = retirement_snapshot(&database, &parent).await;
    assert_eq!(
        right.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone()),
    );
    assert_eq!(retirement_snapshot(&database, &parent).await, sealed);
    assert!(sealed.parent.get_bool("owner_slot_released").unwrap());
    assert_eq!(sealed.quota.as_ref().unwrap().get_i64("fence").unwrap(), 1);
    assert_eq!(
        left.owner_capacity(&parent.owner)
            .await
            .unwrap()
            .retiring_released,
        1
    );
    assert_eq!(
        right
            .admit_sandbox(second_admission.clone())
            .await
            .unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        left.publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let outbox = right.outbox_debts();
    let key_tree = DeterministicKeyTree::new(parent.id.as_str(), &receipt.op_id, receipt.op_fence);
    let kinds = [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
    ];
    let debts = outbox
        .due_in(&[sandbox_shard_id(parent.id.as_str())], now_ms, 4)
        .await
        .unwrap();
    assert_eq!(debts.len(), kinds.len());
    for kind in kinds {
        let candidate = debts.iter().find(|debt| debt.kind == kind).unwrap();
        assert_eq!(candidate.debt_key, key_tree.compensation_debt_key(kind));
        assert_eq!(candidate.origin_fence, Some(receipt.op_fence));
        assert_eq!(
            right
                .publish_retirement(&target, now_ms, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending,
        );
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(
                candidate,
                "fixture-capacity-settlement",
                now_ms,
                now_ms + 60_000,
            )
            .await
            .unwrap()
        else {
            panic!("the original {kind:?} debt must be claimable");
        };
        assert_eq!(
            outbox
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: format!("fixture-capacity-{}", kind.as_str())
                    },
                    now_ms,
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled),
        );
    }
    assert!(matches!(
        right
            .publish_retirement(
                &target,
                DateTime::now().timestamp_millis(),
                Duration::from_secs(60)
            )
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let (a, b) = tokio::join!(
        left.admit_sandbox(first_admission.clone()),
        right.admit_sandbox(second_admission.clone())
    );
    let mut accepted = None;
    for (request, result) in [(first_admission, a), (second_admission, b)] {
        match result {
            Ok(SandboxAdmissionResult::Created(sandbox)) => {
                assert!(accepted.replace((request, sandbox)).is_none())
            }
            Err(
                SandboxStoreError::GlobalCapacityReached | SandboxStoreError::LimitReached { .. },
            ) => {}
            other => panic!("unexpected replacement admission {other:?}"),
        }
    }
    let (accepted, sandbox) = accepted.expect("physical finality opens one replacement slot");
    assert_eq!(
        right.admit_sandbox(accepted).await.unwrap(),
        SandboxAdmissionResult::Existing(sandbox)
    );
    let rows = database.collection::<Document>("sandboxes");
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
    assert_eq!(
        rows.count_documents(doc! { "retired_at": mongodb::bson::Bson::Null })
            .await
            .unwrap(),
        1
    );
    let final_state = retirement_snapshot(&database, &parent).await;
    assert_eq!(sealed.debts.len(), 3);
    assert_eq!(final_state.debts.len(), sealed.debts.len());
    for (original, paid) in sealed.debts.iter().zip(&final_state.debts) {
        for field in ["_id", "op_id", "op_fence", "payload"] {
            assert_eq!(paid.get(field), original.get(field));
        }
        assert_eq!(paid.get_str("status").unwrap(), "settled");
    }
    first.drain().await.unwrap();
    second.drain().await.unwrap();
    database.drop().await.unwrap();
}
