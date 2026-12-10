use super::*;

async fn claim_numbered_sandbox(store: &MongoSandboxStore) -> OperationContext {
    let kind = Kind::Sandbox;
    seed(store).await;
    let seeded = kind.sandbox_operation(store).await.unwrap().unwrap();
    assert_eq!(seeded.lease.op_fence, 1);
    assert_eq!(
        kind.claim(store, "original", at(0), at(5)).await.unwrap(),
        Some(2)
    );
    let original = kind.sandbox_operation(store).await.unwrap().unwrap();
    assert_eq!(original.lease.op_fence, seeded.lease.op_fence + 1);
    assert_eq!(original.lease.owner_member, "original");
    assert_eq!(original.lease.op_id, seeded.lease.op_id);
    assert_eq!(original.lease.originating_fence(), seeded.lease.op_fence);
    original
}

async fn renew(
    store: &MongoSandboxStore,
    operation: &OperationContext,
) -> Confirmed<ActiveOpLease> {
    let phases = store.sandbox_phases("provisioning");
    phases
        .renew_operation_lease(operation, phases.server_time_ms().await.unwrap())
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn numbered_sandbox_renewal_preserves_identity_revision_and_monotonic_expiry() {
    let (client, name) = database("numbered_sandbox_renewal").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    let mut original = claim_numbered_sandbox(&first).await;
    let mut expected_row = Kind::Sandbox.row(&first).await;

    let mut wrong_holder = original.clone();
    wrong_holder.lease.owner_member.push_str("-wrong");
    assert_eq!(renew(&second, &wrong_holder).await, Confirmed::Superseded);
    assert_eq!(Kind::Sandbox.row(&second).await, expected_row);

    for store in [&first, &second] {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let result = renew(store, &original).await;
        let (Confirmed::Applied(lease) | Confirmed::Replayed(lease)) = result else {
            panic!("expected live numbered Sandbox renewal, got {result:?}");
        };
        assert!(lease.lease_until_ms > original.lease.lease_until_ms);
        original.lease.lease_until_ms = lease.lease_until_ms;
        assert_eq!(lease, original.lease);
        expected_row
            .get_document_mut("op_lease")
            .unwrap()
            .insert("lease_until_ms", lease.lease_until_ms);
        assert_eq!(Kind::Sandbox.row(store).await, expected_row);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn expired_numbered_sandbox_holder_cannot_renew_before_or_after_takeover() {
    let (client, name) = database("numbered_sandbox_takeover").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    let kind = Kind::Sandbox;
    let original = claim_numbered_sandbox(&first).await;
    let clock = first.sandbox_phases("provisioning");
    let now = clock.server_time_ms().await.unwrap();
    let remaining_ms = original.lease.lease_until_ms.saturating_sub(now).max(0);
    tokio::time::sleep(Duration::from_millis(remaining_ms as u64 + 25)).await;
    assert!(clock.server_time_ms().await.unwrap() >= original.lease.lease_until_ms);

    let expired = kind.row(&first).await;
    assert_eq!(renew(&first, &original).await, Confirmed::Superseded);
    assert_eq!(kind.row(&first).await, expired);
    assert_eq!(
        kind.claim(&second, "successor", at(0), at(10))
            .await
            .unwrap(),
        Some(3)
    );
    let successor = kind.sandbox_operation(&second).await.unwrap().unwrap();
    assert_eq!(successor.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(successor.lease.owner_member, "successor");
    assert_eq!(successor.lease.op_id, original.lease.op_id);
    assert_eq!(
        successor.lease.originating_fence(),
        original.lease.originating_fence()
    );
    let held = kind.row(&second).await;
    assert_eq!(renew(&first, &original).await, Confirmed::StaleFence);
    assert_eq!(kind.row(&second).await, held);
    assert!(matches!(
        renew(&second, &successor).await,
        Confirmed::Applied(_) | Confirmed::Replayed(_)
    ));
    client.database(&name).drop().await.unwrap();
}
