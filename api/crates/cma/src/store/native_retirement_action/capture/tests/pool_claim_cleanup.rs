use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;
use crate::store::{outbox_debts::PoolClaimCleanupPayload, sandbox_mongo::start_transaction};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::SandboxStore as _,
    SandboxStatus,
};
use layer2_core::DeterministicKeyTree;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_preempts_guard_pending_pool_claim_and_preserves_adopted_receipt() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let debts = database.collection::<Document>("outbox_debts");
    let writer = store.outbox_debts();
    let mut tx = database.client().start_session().await.unwrap();

    // Part 1: Preempting a Provisioning sandbox with a GuardPending PoolClaimCleanup
    // succeeds atomically, activates the cleanup debt to Pending, and holds Retiring
    // until the PoolClaimCleanup debt reaches Settled.
    let mut preempted =
        crate::store::sandbox_mongo_integration_tests::sandbox("sbx_pool_claim_preempt");
    preempted.status = SandboxStatus::Provisioning;
    preempted.credential.key_generation = 0;
    preempted.credential.delivered = false;
    preempted.credential.current = None;
    let preempt_lease = ActiveOpLease::successor(
        None,
        "provision-preempt-fixture".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-manager".into(),
        now_ms,
    )
    .unwrap();
    preempted.hydrate_operation_lease(Some(preempt_lease.clone()));
    store.create_sandbox(preempted.clone()).await.unwrap();
    store
        .sandboxes
        .update_one(
            doc! { "_id": preempted.id.as_str() },
            doc! { "$set": { "op_lease": bson::serialize_to_document(&preempt_lease).unwrap() } },
        )
        .await
        .unwrap();
    let preempt_prior = Origin {
        resource: DebtResource::Sandbox(preempted.id.clone()),
        sandbox_id: preempted.id.clone(),
        owner_id: preempted.owner.clone(),
        op_id: preempt_lease.op_id.clone(),
        op_fence: preempt_lease.op_fence,
        write_fence: preempt_lease.op_fence,
    };
    let preempt_payload = PoolClaimCleanupPayload {
        claim_key: preempt_prior.key_tree().pool_claim_lease_key().to_string(),
        pool_id: "pool-preempt-fixture".into(),
        claim_name: crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(
            "preempt-claim",
        ),
        sandbox_id: preempted.id.to_string(),
        is_prepared_refill: false,
        claim_uid: None,
        last_known_sandbox_name: None,
        last_known_sandbox_uid: None,
        last_known_pvc_uid: None,
    };
    start_transaction(&mut tx).await.unwrap();
    let (preempt_debt_key, _) = writer
        .insert_pool_claim_guard(&mut tx, &preempt_prior, &preempt_payload, now_ms - 10)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();

    let preempt_request = RetireRequest {
        sandbox_id: &preempted.id,
        owner: &preempted.owner,
        op_id: "retire-preempt-fixture",
        member: "fixture-manager",
        now_ms,
    };
    let RetirementOutcome::Sealed(preempt_receipt) =
        store.seal_retirement(&preempt_request).await.unwrap()
    else {
        panic!("retirement must preempt Provisioning with GuardPending PoolClaimCleanup");
    };
    assert_eq!(preempt_receipt.op_fence, 2);
    assert_eq!(
        store
            .get_sandbox(&preempted.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Retiring
    );
    let activated = debts
        .find_one(doc! { "_id": &preempt_debt_key })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(activated.get_str("status").unwrap(), "pending");
    assert_eq!(activated.get_i64("next_attempt_at_ms").unwrap(), now_ms);
    assert_eq!(activated.get_str("op_id").unwrap(), preempt_lease.op_id);
    assert_eq!(activated.get_i64("op_fence").unwrap(), 1);

    let target = crate::sandbox::native_retire::RetireTarget {
        sandbox_id: &preempted.id,
        owner: &preempted.owner,
        op_id: &preempt_receipt.op_id,
        write_fence: preempt_receipt.op_fence,
    };
    start_transaction(&mut tx).await.unwrap();
    let pending_pub = crate::store::sandbox_transactions::atomic_retire::publish_in_transaction(
        &store,
        &mut tx,
        &target,
        now_ms,
        std::time::Duration::from_secs(60),
    )
    .await
    .unwrap();
    tx.abort_transaction().await.unwrap();
    assert_eq!(
        pending_pub,
        crate::sandbox::native_retire::RetirementPublication::Pending
    );

    debts
        .update_one(
            doc! { "_id": &preempt_debt_key },
            doc! { "$set": {
                "status": "settled",
                "settlement": { "at_ms": now_ms, "evidence_id": "k8s-claim-absent:preempt-claim:uid:u1" },
            } },
        )
        .await
        .unwrap();
    // These records are outside the cleanup query. Reading any would fail debt validation.
    debts
        .insert_many([
            doc! {
                "_id": "foreign-owner-cleanup",
                "debt_key": "foreign-owner-cleanup",
                "sandbox_id": preempted.id.as_str(),
                "owner_id": "different-owner",
                "kind": "pool_claim_cleanup",
            },
            doc! {
                "_id": "foreign-sandbox-cleanup",
                "debt_key": "foreign-sandbox-cleanup",
                "sandbox_id": "different-sandbox",
                "owner_id": preempted.owner.as_str(),
                "kind": "pool_claim_cleanup",
            },
            doc! {
                "_id": "other-debt-kind",
                "debt_key": "other-debt-kind",
                "sandbox_id": preempted.id.as_str(),
                "owner_id": preempted.owner.as_str(),
                "kind": "credential_revoke",
            },
        ])
        .await
        .unwrap();
    start_transaction(&mut tx).await.unwrap();
    let retired_pub = crate::store::sandbox_transactions::atomic_retire::publish_in_transaction(
        &store,
        &mut tx,
        &target,
        now_ms,
        std::time::Duration::from_secs(60),
    )
    .await
    .unwrap();
    tx.commit_transaction().await.unwrap();
    assert!(matches!(
        retired_pub,
        crate::sandbox::native_retire::RetirementPublication::Retired { .. }
    ));

    debts
        .delete_many(doc! { "_id": { "$in": [
            "foreign-owner-cleanup", "foreign-sandbox-cleanup", "other-debt-kind"
        ] } })
        .await
        .unwrap();

    // Part 2: Corrupt debt and adopted detached Home authority preservation.
    let mut parent =
        crate::store::sandbox_mongo_integration_tests::sandbox("sbx_pool_claim_retirement");
    parent.status = SandboxStatus::Provisioning;
    parent.credential.key_generation = 0;
    parent.credential.delivered = false;
    parent.credential.current = None;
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
    let corrupted = store
        .sandboxes
        .find_one(parent_key.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.get_sandbox(&parent.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store.seal_retirement(&request).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        store.sandboxes.find_one(parent_key.clone()).await.unwrap(),
        Some(corrupted)
    );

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
    let retiring = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(retiring.lifecycle.home, published.lifecycle.home);
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    // Older writers only saved the adopted authority and the exact Home debt.
    let parent_key = doc! {"_id": parent.id.as_str()};
    store.sandboxes.update_one(parent_key.clone(), doc! {
        "$unset": {"record.lifecycle.home":""},
        "$set": {"op_lease.owner_member":"successor","op_lease.admitted_fence":2_i64,"op_lease.op_fence":3_i64}
    }).await.unwrap();
    let historical = store
        .sandboxes
        .find_one(parent_key.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    store
        .sandboxes
        .update_one(
            parent_key.clone(),
            doc! {
                "$set":{"retirement_expected_debt_groups.home.debts.0.key":"b".repeat(64)}
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store.get_sandbox(&parent.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store
        .sandboxes
        .replace_one(parent_key, historical)
        .await
        .unwrap();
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
