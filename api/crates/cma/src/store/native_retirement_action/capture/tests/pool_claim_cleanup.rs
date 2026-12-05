use super::*;
use crate::store::{outbox_debts::PoolClaimCleanupPayload, sandbox_mongo::start_transaction};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStore as _,
    SandboxLifecycleBlocker, SandboxStatus,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_waits_for_pool_claim_cleanup_and_preserves_its_receipt() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut parent =
        crate::store::sandbox_mongo_integration_tests::sandbox("sbx_pool_claim_retirement");
    parent.status = SandboxStatus::Provisioning;
    parent.credential.key_generation = 0;
    parent.credential.delivered = false;
    parent.credential.current = None;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let lease = ActiveOpLease::successor(
        None,
        "provision-fixture".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-manager".into(),
        now_ms,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease.clone()));
    store.create_sandbox(parent.clone()).await.unwrap();
    store
        .sandboxes
        .update_one(
            doc! { "_id": parent.id.as_str() },
            doc! { "$set": { "op_lease": bson::serialize_to_document(&lease).unwrap() } },
        )
        .await
        .unwrap();
    let prior = Origin {
        resource: DebtResource::Sandbox(parent.id.clone()),
        sandbox_id: parent.id.clone(),
        owner_id: parent.owner.clone(),
        op_id: lease.op_id,
        op_fence: lease.op_fence,
        write_fence: lease.op_fence,
    };
    let payload = PoolClaimCleanupPayload {
        claim_key: prior.key_tree().pool_claim_lease_key().to_string(),
        pool_id: "pool-fixture".into(),
        claim_name: "claim-fixture".into(),
        sandbox_id: parent.id.to_string(),
        is_prepared_refill: false,
        last_known_sandbox_name: None,
    };
    let debts = database.collection::<Document>("outbox_debts");
    let writer = store.outbox_debts();
    let mut tx = database.client().start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    let (debt_key, _) = writer
        .insert_pool_claim_guard(&mut tx, &prior, &payload, now_ms)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();

    let parent_before = store.get_sandbox(&parent.id).await.unwrap();
    let key = doc! { "_id": &debt_key };
    let active = debts.find_one(key.clone()).await.unwrap().unwrap();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "retire-fixture",
        member: "fixture-manager",
        now_ms,
    };
    assert_eq!(
        store.seal_retirement(&request).await,
        Err(SandboxStoreError::LifecycleBusy {
            status: SandboxStatus::Provisioning,
            reason: SandboxLifecycleBlocker::WorkInProgress,
        })
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), parent_before);
    assert_eq!(
        debts.find_one(key.clone()).await.unwrap().as_ref(),
        Some(&active)
    );

    debts
        .update_one(
            key.clone(),
            doc! { "$set": { "kind": "unknown_fixture_debt" } },
        )
        .bypass_document_validation(true)
        .await
        .unwrap();
    assert!(matches!(
        store.seal_retirement(&request).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), parent_before);
    debts.replace_one(key.clone(), active).await.unwrap();

    start_transaction(&mut tx).await.unwrap();
    writer
        .settle_pool_claim_guard_on_adopt(&mut tx, &debt_key, now_ms)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    let settled = debts.find_one(key.clone()).await.unwrap().unwrap();
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("settled pool claim cleanup must allow retirement");
    };
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(debts.find_one(key).await.unwrap(), Some(settled));
    database.drop().await.unwrap();
}
