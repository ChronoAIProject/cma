use super::*;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::{outbox_debts::PoolClaimCleanupPayload, sandbox_mongo::start_transaction};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStore as _,
    SandboxLifecycleBlocker, SandboxStatus,
};
use layer2_core::DeterministicKeyTree;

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
    let mut home = native_home(&parent.id);
    home.native_pool = None;
    home.receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim
        .name = crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name("claim");
    let attachment = home.attachment().unwrap();
    let native = attachment.receipt.native_authority.as_deref().unwrap();
    let detached = DetachedHomeAuthority {
        claim_name: native.claim.name.clone(),
        claim_uid: native.claim.uid.clone(),
        sandbox_name: native.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: native.sandbox_uid.clone(),
        pvc_name: attachment.receipt.storage_reference.clone(),
        pvc_uid: native.pvc_uid.clone(),
        pool_id: native.claim.request.pool.config_sha256.clone(),
        image: native.claim.request.pool.spec.image.uri.clone(),
        home_attachment: attachment.clone(),
        home_receipt: attachment.receipt.clone(),
    };
    let detached = bson::serialize_to_document(&detached).unwrap();
    store
        .sandboxes
        .update_one(
            doc! { "_id": parent.id.as_str() },
            doc! { "$set": {
                "op_lease": bson::serialize_to_document(&lease).unwrap(),
                detached_home::ALLOCATION_DISPATCH: {
                    "op_id": &lease.op_id,
                    "origin_fence": 1_i64,
                    "allocation_id": DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
                    "runtime_generation": 1_i64,
                },
            } },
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
        pool_id: native.claim.request.pool.config_sha256.clone(),
        claim_name: native.claim.name.clone(),
        sandbox_id: parent.id.to_string(),
        is_prepared_refill: false,
        claim_uid: None,
        last_known_sandbox_name: None,
        last_known_sandbox_uid: None,
        last_known_pvc_uid: None,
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
    assert!(matches!(
        store.seal_retirement(&request).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), parent_before);

    let parent_key = doc! { "_id": parent.id.as_str() };
    let mut mismatched = detached.clone();
    mismatched.insert("pvc_uid", "replacement-pvc");
    store
        .sandboxes
        .update_one(
            parent_key.clone(),
            doc! { "$set": { detached_home::DETACHED_AUTHORITY: mismatched } },
        )
        .await
        .unwrap();
    assert!(matches!(
        store.seal_retirement(&request).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), parent_before);

    let unpublished = doc! {
        detached_home::ALLOCATION_DISPATCH: {
            "op_id": &prior.op_id,
            "origin_fence": 1_i64,
            "allocation_id": DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            "runtime_generation": 1_i64,
        },
        detached_home::DETACHED_AUTHORITY: &detached,
    };
    let adopted = super::super::super::transaction::AdoptedPoolClaim {
        op_id: prior.op_id.clone(),
        fence: prior.op_fence,
        payload,
    };
    let mut published = parent.clone();
    published.lifecycle.home = Some(Box::new(home));
    assert!(
        detached_home::unpublished(&unpublished, &published, Some(&adopted))
            .unwrap()
            .is_none()
    );

    store
        .sandboxes
        .update_one(
            parent_key,
            doc! { "$set": { detached_home::DETACHED_AUTHORITY: detached } },
        )
        .await
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("retirement must account for the detached Home");
    };
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    let cleanup = doc! { "sandbox_id": parent.id.as_str(), "kind": "home_storage_release" };
    assert_eq!(debts.count_documents(cleanup.clone()).await.unwrap(), 1);
    let payload = debts.find_one(cleanup).await.unwrap().unwrap();
    assert_eq!(
        payload.get_document("payload").unwrap(),
        &bson::serialize_to_document(&crate::store::outbox_debts::HomeTarget {
            allocation_id: native.claim.sandbox_name.clone().unwrap(),
            allocation_uid: native.sandbox_uid.clone(),
            home: attachment.request.clone(),
            receipt: Some(attachment.receipt.clone()),
        })
        .unwrap()
    );
    assert_eq!(debts.find_one(key).await.unwrap(), Some(settled));
    database.drop().await.unwrap();
}
