use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer3_adapter::{RuntimeHandle, RuntimeStatus};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_runtime_grant_expired_numbered_claim_cannot_dispatch_or_publish() {
    let (client, name, store) = database().await;
    let db = client.database(&name);
    let (sandbox, grant) = retained_fixture(&store, "retained-legacy-claim").await;
    let request = &grant.request;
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
            request.clone(),
            Some(RetainedRuntimeGrantPolicy {
                release_key: &grant.release_key,
                catalog_sha256: &grant.catalog_sha256,
                owner_scope_sha256: &grant.owner_scope_sha256,
                target_image: &request.target_image,
                target_config_digest: &request.target_config_digest,
            }),
        )
        .await
        .unwrap();

    let admitted = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
    let incumbent = store
        .read_admitted_sandbox_operation(&sandbox.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incumbent.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(incumbent.lease.phase, OpExecPhase::Executing);
    assert_eq!(incumbent.lease.op_id, receipt.operation_id);
    assert_eq!(incumbent.runtime_generation, receipt.successor_generation);
    assert_eq!(admitted.operation_lease(), Some(&incumbent.lease));
    assert_eq!(
        admitted.lifecycle.runtime_generation_high_water,
        receipt.successor_generation
    );
    let original = admitted.retained_runtime_binding().unwrap();
    let runtime = RuntimeHandle::new(original.runtime_id.clone());
    let observation: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": sandbox.id,
        "generation": receipt.successor_generation,
        "home_identity": receipt.request.predecessor.home_identity,
        "boot_id": "a".repeat(32),
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let phases = store.sandbox_phases("reviving");
    let now = phases.server_time_ms().await.unwrap();
    let updated = store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": {"op_lease.lease_until_ms": now - 1}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let expired = store
        .read_admitted_sandbox_operation(&sandbox.id, shard)
        .await
        .unwrap()
        .unwrap();
    let before = rows(&store, &sandbox).await;
    let expired_parent = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let dispatch_digest = "a".repeat(64);
    let receipt_digest = "b".repeat(64);
    assert_eq!(
        store
            .confirm_revive_batch_dispatch(
                &expired,
                &expired_parent,
                &runtime,
                &observation,
                &dispatch_digest,
                &[]
            )
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(
        store
            .publish_retained_revive(
                &expired,
                &dispatch_digest,
                &receipt_digest,
                None,
                |_| panic!("expired custody must not verify a publication")
            )
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(rows(&store, &sandbox).await, before);

    let successor = match phases
        .claim_expired_operation(&expired, "successor-member", expired.owner_epoch + 1)
        .await
        .unwrap()
    {
        Confirmed::Applied(next) => next,
        _ => panic!("successor failed to acquire expired operation"),
    };
    assert_eq!(successor.lease.op_id, expired.lease.op_id);
    assert!(successor.lease.op_fence > expired.lease.op_fence);
    assert_eq!(
        successor.lease.originating_fence(),
        expired.lease.originating_fence()
    );
    assert_eq!(successor.lease.deadline_at_ms, expired.lease.deadline_at_ms);
    assert_eq!(successor.runtime_generation, receipt.successor_generation);
    let current = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    let before = rows(&store, &sandbox).await;
    assert_eq!(
        store
            .publish_retained_revive(
                &expired,
                &dispatch_digest,
                &receipt_digest,
                None,
                |_| panic!("displaced custody must not verify a publication")
            )
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(rows(&store, &sandbox).await, before);

    let published = store
        .publish_original_image_fixture(&successor, &current, &runtime, &observation)
        .await;
    assert_eq!(published.status, SandboxStatus::Active);
    assert!(published.in_flight_operation().is_none());
    assert_eq!(published.operation_lease(), Some(&successor.lease));
    assert_eq!(
        published.runtime.as_ref().unwrap().provision_generation,
        Some(receipt.successor_generation)
    );
    assert_eq!(
        published.runtime.as_ref().unwrap().runtime_version,
        original.runtime_version
    );
    assert_eq!(published.lifecycle.home, sandbox.lifecycle.home);
    assert_eq!(
        published.pending_followup_update(),
        Some(receipt.request.target_image.as_str())
    );
    db.drop().await.unwrap();
}
