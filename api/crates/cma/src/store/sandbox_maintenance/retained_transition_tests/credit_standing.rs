use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::CreditAdmission;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_grant_checks_fresh_standing_before_start_and_replays_its_receipt() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let db = client.database(&name);
    let (sandbox, grant) = retained_fixture(&store, "retained-credit").await;
    let request = &grant.request;
    let fresh = || RetainedRuntimeGrantPolicy {
        release_key: &grant.release_key,
        catalog_sha256: &grant.catalog_sha256,
        owner_scope_sha256: &grant.owner_scope_sha256,
        target_image: &request.target_image,
        target_config_digest: &request.target_config_digest,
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
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();

    let mut drifted = request.clone();
    drifted.expected_revision += 1;
    assert!(store
        .redeem_retained_runtime_grant(&db, drifted, Some(fresh()))
        .await
        .is_err());
    assert!(standing.calls().is_empty());

    let before = rows(&store, &sandbox).await;
    assert_eq!(
        store
            .redeem_retained_runtime_grant(&db, request.clone(), Some(fresh()))
            .await,
        Err(SandboxStoreError::CreditRestricted)
    );
    assert_eq!(rows(&store, &sandbox).await, before);
    let saved = store
        .read_retained_runtime_grant(&request.owner, &request.grant_id)
        .await
        .unwrap();
    assert!(saved == grant);

    standing.set(CreditAdmission::Allowed);
    let receipt = store
        .redeem_retained_runtime_grant(&db, request.clone(), Some(fresh()))
        .await
        .unwrap();
    assert_eq!(&receipt.request, request);
    let admitted = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(admitted.revision, sandbox.revision + 1);
    assert_eq!(
        admitted.admitted_retained_runtime_transition(),
        Some(&receipt)
    );
    let committed = rows(&store, &sandbox).await;
    let calls = ["preflight", "session", "preflight", "session"].map(|phase| (phase, request.owner.clone()));
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store
            .redeem_retained_runtime_grant(&db, request.clone(), Some(fresh()))
            .await
            .unwrap(),
        receipt,
    );
    assert_eq!(rows(&store, &sandbox).await, committed);
    assert_eq!(standing.calls(), calls);
    db.drop().await.unwrap();
}
